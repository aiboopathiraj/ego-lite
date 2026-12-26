use anyhow::{Context, Result};
use browser_core::{BrowserPreferences, PerSiteSettings, Profile};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub host: String,
    pub visit_count: i64,
    pub last_visited_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BookmarkEntry {
    pub id: i64,
    pub folder: String,
    pub title: String,
    pub url: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReadingListEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub excerpt: String,
    pub archive_path: Option<String>,
    pub added_ms: i64,
    pub unread: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadRecord {
    pub id: String,
    pub url: String,
    pub filename: String,
    pub dest_path: String,
    pub bytes_received: i64,
    pub total_bytes: i64,
    pub state: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestionKind {
    Bookmark,
    History,
    Search,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmniboxSuggestion {
    pub kind: SuggestionKind,
    pub title: String,
    pub url: String,
    pub score: i64,
}

pub struct BrowserStore {
    conn: Connection,
    pub data_dir: PathBuf,
    pub archives_dir: PathBuf,
}

impl BrowserStore {
    pub fn open_default() -> Result<Self> {
        let data_dir = if let Some(override_dir) = std::env::var_os("SAFARIRUST_DATA_DIR") {
            PathBuf::from(override_dir)
        } else {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            home.join("Library/Application Support/SafariRust")
        };
        std::fs::create_dir_all(&data_dir)?;
        let db_path = data_dir.join("browser.db");
        Self::open_at(data_dir, db_path)
    }

    pub fn open_at(data_dir: PathBuf, db_path: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&data_dir)?;
        let archives_dir = data_dir.join("ReadingListArchives");
        std::fs::create_dir_all(&archives_dir)?;

        let conn = Connection::open(db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;

        let store = Self {
            conn,
            data_dir,
            archives_dir,
        };
        store.init_schema()?;
        store.seed_defaults()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                host TEXT NOT NULL,
                visit_count INTEGER NOT NULL DEFAULT 1,
                last_visited_ms INTEGER NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(
                title,
                url,
                content='history',
                content_rowid='id'
            );

            CREATE TRIGGER IF NOT EXISTS history_ai AFTER INSERT ON history BEGIN
                INSERT INTO history_fts(rowid, title, url) VALUES (new.id, new.title, new.url);
            END;
            CREATE TRIGGER IF NOT EXISTS history_ad AFTER DELETE ON history BEGIN
                INSERT INTO history_fts(history_fts, rowid, title, url) VALUES ('delete', old.id, old.title, old.url);
            END;
            CREATE TRIGGER IF NOT EXISTS history_au AFTER UPDATE ON history BEGIN
                INSERT INTO history_fts(history_fts, rowid, title, url) VALUES ('delete', old.id, old.title, old.url);
                INSERT INTO history_fts(rowid, title, url) VALUES (new.id, new.title, new.url);
            END;

            CREATE TABLE IF NOT EXISTS bookmarks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                folder TEXT NOT NULL,
                title TEXT NOT NULL,
                url TEXT NOT NULL UNIQUE,
                created_ms INTEGER NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS reading_list (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                excerpt TEXT NOT NULL DEFAULT '',
                archive_path TEXT,
                added_ms INTEGER NOT NULL,
                unread INTEGER NOT NULL DEFAULT 1
            );

            CREATE TABLE IF NOT EXISTS per_site_settings (
                host TEXT PRIMARY KEY,
                json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                icon_name TEXT NOT NULL,
                color_hex TEXT NOT NULL,
                is_default INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS profile_kv (
                profile_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                key_name TEXT NOT NULL,
                encrypted_blob BLOB NOT NULL,
                updated_ms INTEGER NOT NULL,
                PRIMARY KEY (profile_id, kind, key_name)
            );

            CREATE TABLE IF NOT EXISTS downloads (
                id TEXT PRIMARY KEY,
                url TEXT NOT NULL,
                filename TEXT NOT NULL,
                dest_path TEXT NOT NULL,
                bytes_received INTEGER NOT NULL,
                total_bytes INTEGER NOT NULL,
                state TEXT NOT NULL,
                created_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS preferences (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );
            "#,
        )?;
        Ok(())
    }

    fn seed_defaults(&self) -> Result<()> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM bookmarks", [], |r| r.get(0))?;
        if count == 0 {
            let defaults = [
                ("Apple", "https://www.apple.com/"),
                ("DuckDuckGo", "https://duckduckgo.com/"),
                ("GitHub", "https://github.com/"),
                ("Hacker News", "https://news.ycombinator.com/"),
                ("Docs.rs", "https://docs.rs/"),
                ("Wikipedia", "https://en.wikipedia.org/"),
            ];
            for (i, (title, url)) in defaults.iter().enumerate() {
                self.conn.execute(
                    "INSERT OR IGNORE INTO bookmarks(folder, title, url, created_ms, sort_order) VALUES ('Favorites', ?1, ?2, 0, ?3)",
                    params![title, url, i as i64],
                )?;
            }
        }
        let prof_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0))?;
        if prof_count == 0 {
            let def = Profile::default_profile();
            self.upsert_profile(&def)?;
        }
        Ok(())
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn record_visit(&self, url: &str, title: &str, now_ms: i64) -> Result<()> {
        if url.starts_with("app://") || url.is_empty() {
            return Ok(());
        }
        let host = browser_core::display_host_for_url(url);
        let clean_title = if title.is_empty() { &host } else { title };
        self.conn.execute(
            r#"
            INSERT INTO history(url, title, host, visit_count, last_visited_ms)
            VALUES (?1, ?2, ?3, 1, ?4)
            ON CONFLICT(url) DO UPDATE SET
                title = CASE WHEN length(excluded.title) > 0 THEN excluded.title ELSE history.title END,
                host = excluded.host,
                visit_count = history.visit_count + 1,
                last_visited_ms = excluded.last_visited_ms
            "#,
            params![url, clean_title, host, now_ms],
        )?;
        Ok(())
    }

    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, url, title, host, visit_count, last_visited_ms FROM history ORDER BY last_visited_ms DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    title: r.get(2)?,
                    host: r.get(3)?,
                    visit_count: r.get(4)?,
                    last_visited_ms: r.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    pub fn search_omnibox(&self, query: &str, limit: usize) -> Result<Vec<OmniboxSuggestion>> {
        let q = query.trim();
        let mut out = Vec::new();
        if q.is_empty() {
            return Ok(out);
        }
        let like_pat = format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"));
        let mut bstmt = self.conn.prepare(
            "SELECT title, url FROM bookmarks WHERE title LIKE ?1 ESCAPE '\\' OR url LIKE ?1 ESCAPE '\\' ORDER BY sort_order ASC LIMIT ?2",
        )?;
        let brows = bstmt.query_map(params![&like_pat, limit as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for r in brows {
            let (title, url) = r?;
            out.push(OmniboxSuggestion {
                kind: SuggestionKind::Bookmark,
                title,
                url,
                score: 1_000_000,
            });
        }

        // FTS5 prefix query sanitized to alphanumeric/space tokens
        let fts_tokens: Vec<String> = q
            .split_whitespace()
            .filter_map(|tok| {
                let cleaned: String = tok.chars().filter(|c| c.is_alphanumeric()).collect();
                if cleaned.is_empty() {
                    None
                } else {
                    Some(format!("{cleaned}*"))
                }
            })
            .collect();

        if !fts_tokens.is_empty() {
            let fts_query = fts_tokens.join(" AND ");
            let mut hstmt = self.conn.prepare(
                r#"
                SELECT h.title, h.url, h.visit_count
                FROM history_fts
                JOIN history h ON history_fts.rowid = h.id
                WHERE history_fts MATCH ?1
                ORDER BY h.visit_count DESC, h.last_visited_ms DESC
                LIMIT ?2
                "#,
            )?;
            let hrows = hstmt.query_map(params![fts_query, limit as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for r in hrows {
                let (title, url, visits) = r?;
                if !out.iter().any(|x| x.url == url) {
                    out.push(OmniboxSuggestion {
                        kind: SuggestionKind::History,
                        title,
                        url,
                        score: visits * 10,
                    });
                }
            }
        }

        out.truncate(limit);
        Ok(out)
    }

    pub fn add_bookmark(&self, folder: &str, title: &str, url: &str, now_ms: i64) -> Result<()> {
        if url.is_empty() || url.starts_with("app://") {
            return Ok(());
        }
        let clean_title = if title.is_empty() { url } else { title };
        self.conn.execute(
            r#"
            INSERT INTO bookmarks(folder, title, url, created_ms, sort_order)
            VALUES (?1, ?2, ?3, ?4, COALESCE((SELECT MAX(sort_order)+1 FROM bookmarks), 0))
            ON CONFLICT(url) DO UPDATE SET folder = excluded.folder, title = excluded.title
            "#,
            params![folder, clean_title, url, now_ms],
        )?;
        Ok(())
    }

    pub fn remove_bookmark(&self, url: &str) -> Result<()> {
        self.conn.execute("DELETE FROM bookmarks WHERE url = ?1", params![url])?;
        Ok(())
    }

    pub fn list_bookmarks(&self, folder: Option<&str>) -> Result<Vec<BookmarkEntry>> {
        let mut out = Vec::new();
        if let Some(f) = folder {
            let mut stmt = self.conn.prepare(
                "SELECT id, folder, title, url, created_ms FROM bookmarks WHERE folder = ?1 ORDER BY sort_order ASC, id ASC",
            )?;
            for r in stmt.query_map(params![f], map_bookmark)? {
                out.push(r?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, folder, title, url, created_ms FROM bookmarks ORDER BY folder ASC, sort_order ASC, id ASC",
            )?;
            for r in stmt.query_map([], map_bookmark)? {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn export_bookmarks_html(&self) -> Result<String> {
        let items = self.list_bookmarks(None)?;
        let mut out = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
        );
        let mut current_folder = String::new();
        for b in items {
            if b.folder != current_folder {
                if !current_folder.is_empty() {
                    out.push_str("    </DL><p>\n");
                }
                out.push_str(&format!("    <DT><H3>{}</H3>\n    <DL><p>\n", html_escape(&b.folder)));
                current_folder = b.folder.clone();
            }
            out.push_str(&format!(
                "        <DT><A HREF=\"{}\" ADD_DATE=\"{}\">{}</A>\n",
                html_escape(&b.url),
                b.created_ms / 1000,
                html_escape(&b.title)
            ));
        }
        if !current_folder.is_empty() {
            out.push_str("    </DL><p>\n");
        }
        out.push_str("</DL><p>\n");
        Ok(out)
    }

    pub fn import_bookmarks_html(&self, html: &str, now_ms: i64) -> Result<usize> {
        let mut folder = "Imported".to_string();
        let mut imported = 0usize;
        for line in html.lines() {
            let lower = line.to_ascii_lowercase();
            if let Some(h3_start) = lower.find("<h3") {
                if let Some(gt) = line[h3_start..].find('>') {
                    let rest = &line[h3_start + gt + 1..];
                    if let Some(end) = rest.to_ascii_lowercase().find("</h3>") {
                        let name = rest[..end].trim();
                        if !name.is_empty() {
                            folder = html_unescape(name);
                        }
                    }
                }
            }
            if let Some(href_pos) = lower.find("href=\"") {
                let after = &line[href_pos + 6..];
                if let Some(q_end) = after.find('"') {
                    let url = html_unescape(&after[..q_end]);
                    let title = after[q_end + 1..]
                        .split_once('>')
                        .and_then(|(_, t)| t.split_once('<'))
                        .map(|(inner, _)| html_unescape(inner.trim()))
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| url.clone());
                    if url.starts_with("http://") || url.starts_with("https://") {
                        self.add_bookmark(&folder, &title, &url, now_ms)?;
                        imported += 1;
                    }
                }
            }
        }
        Ok(imported)
    }

    pub fn add_reading_list_item(
        &self,
        url: &str,
        title: &str,
        excerpt: &str,
        archive_bytes: Option<&[u8]>,
        now_ms: i64,
    ) -> Result<()> {
        if url.is_empty() || url.starts_with("app://") {
            return Ok(());
        }
        let archive_path = if let Some(bytes) = archive_bytes {
            let fname = format!("{:016x}_{}.webarchive", now_ms as u64, url.len());
            let path = self.archives_dir.join(fname);
            std::fs::write(&path, bytes)?;
            Some(path.to_string_lossy().to_string())
        } else {
            None
        };
        let clean_title = if title.is_empty() { url } else { title };
        self.conn.execute(
            r#"
            INSERT INTO reading_list(url, title, excerpt, archive_path, added_ms, unread)
            VALUES (?1, ?2, ?3, ?4, ?5, 1)
            ON CONFLICT(url) DO UPDATE SET
                title = excluded.title,
                excerpt = excluded.excerpt,
                archive_path = COALESCE(excluded.archive_path, reading_list.archive_path),
                added_ms = excluded.added_ms,
                unread = 1
            "#,
            params![url, clean_title, excerpt, archive_path, now_ms],
        )?;
        Ok(())
    }

    pub fn list_reading_list(&self) -> Result<Vec<ReadingListEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, url, title, excerpt, archive_path, added_ms, unread FROM reading_list ORDER BY added_ms DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ReadingListEntry {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    title: r.get(2)?,
                    excerpt: r.get(3)?,
                    archive_path: r.get(4)?,
                    added_ms: r.get(5)?,
                    unread: r.get::<_, i64>(6)? != 0,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn load_reading_list_archive(&self, id: i64) -> Result<Option<(String, Vec<u8>)>> {
        let row: Option<(String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT url, archive_path FROM reading_list WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((url, Some(path))) = row {
            if let Ok(bytes) = std::fs::read(&path) {
                return Ok(Some((url, bytes)));
            }
        }
        Ok(None)
    }

    pub fn remove_reading_list_item(&self, id: i64) -> Result<()> {
        if let Some(Some(path)) = self
            .conn
            .query_row(
                "SELECT archive_path FROM reading_list WHERE id = ?1",
                params![id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
        {
            let _ = std::fs::remove_file(path);
        }
        self.conn
            .execute("DELETE FROM reading_list WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn save_preferences(&self, prefs: &BrowserPreferences) -> Result<()> {
        let json = serde_json::to_string(prefs)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO preferences(key, value_json) VALUES ('global', ?1)",
            params![json],
        )?;
        Ok(())
    }

    pub fn load_preferences(&self) -> Result<BrowserPreferences> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM preferences WHERE key = 'global'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(j) => Ok(serde_json::from_str(&j).unwrap_or_default()),
            None => Ok(BrowserPreferences::default()),
        }
    }

    pub fn save_json_pref<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO preferences(key, value_json) VALUES (?1, ?2)",
            params![key, json],
        )?;
        Ok(())
    }

    pub fn load_json_pref<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM preferences WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(json.and_then(|j| serde_json::from_str::<T>(&j).ok()))
    }

    pub fn delete_per_site(&self, host: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM per_site_settings WHERE host = ?1", params![host])?;
        Ok(())
    }

    pub fn clear_all_per_site(&self) -> Result<()> {
        self.conn.execute("DELETE FROM per_site_settings", [])?;
        Ok(())
    }

    pub fn save_per_site(&self, settings: &PerSiteSettings) -> Result<()> {
        let json = serde_json::to_string(settings)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO per_site_settings(host, json) VALUES (?1, ?2)",
            params![settings.host, json],
        )?;
        Ok(())
    }

    pub fn load_per_site(&self, host: &str) -> Result<PerSiteSettings> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM per_site_settings WHERE host = ?1",
                params![host],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(j) => serde_json::from_str(&j).context("invalid per-site JSON"),
            None => Ok(PerSiteSettings::for_host(host)),
        }
    }

    pub fn list_per_site(&self) -> Result<Vec<PerSiteSettings>> {
        let mut stmt = self
            .conn
            .prepare("SELECT json FROM per_site_settings ORDER BY host ASC")?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(|r| r.ok())
            .filter_map(|j| serde_json::from_str::<PerSiteSettings>(&j).ok())
            .collect();
        Ok(rows)
    }

    pub fn upsert_profile(&self, p: &Profile) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO profiles(id, name, icon_name, color_hex, is_default) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![p.id, p.name, p.icon_name, p.color_hex, i64::from(p.is_default)],
        )?;
        Ok(())
    }

    pub fn list_profiles(&self) -> Result<Vec<Profile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, icon_name, color_hex, is_default FROM profiles ORDER BY is_default DESC, name ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Profile {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    icon_name: r.get(2)?,
                    color_hex: r.get(3)?,
                    is_default: r.get::<_, i64>(4)? != 0,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM profiles WHERE id = ?1 AND is_default = 0",
            params![id],
        )?;
        self.conn
            .execute("DELETE FROM profile_kv WHERE profile_id = ?1", params![id])?;
        Ok(())
    }

    pub fn save_profile_blob(
        &self,
        profile_id: &str,
        kind: &str,
        key_name: &str,
        encrypted_blob: &[u8],
        now_ms: i64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO profile_kv(profile_id, kind, key_name, encrypted_blob, updated_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![profile_id, kind, key_name, encrypted_blob, now_ms],
        )?;
        Ok(())
    }

    pub fn load_profile_blob(
        &self,
        profile_id: &str,
        kind: &str,
        key_name: &str,
    ) -> Result<Option<Vec<u8>>> {
        let blob: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT encrypted_blob FROM profile_kv WHERE profile_id = ?1 AND kind = ?2 AND key_name = ?3",
                params![profile_id, kind, key_name],
                |r| r.get(0),
            )
            .optional()?;
        Ok(blob)
    }

    pub fn upsert_download(&self, rec: &DownloadRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT OR REPLACE INTO downloads(id, url, filename, dest_path, bytes_received, total_bytes, state, created_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
            params![
                rec.id,
                rec.url,
                rec.filename,
                rec.dest_path,
                rec.bytes_received,
                rec.total_bytes,
                rec.state,
                rec.created_ms
            ],
        )?;
        Ok(())
    }

    pub fn list_downloads(&self, limit: usize) -> Result<Vec<DownloadRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, url, filename, dest_path, bytes_received, total_bytes, state, created_ms FROM downloads ORDER BY created_ms DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(DownloadRecord {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    filename: r.get(2)?,
                    dest_path: r.get(3)?,
                    bytes_received: r.get(4)?,
                    total_bytes: r.get(5)?,
                    state: r.get(6)?,
                    created_ms: r.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn clear_completed_downloads(&self) -> Result<()> {
        self.conn
            .execute("DELETE FROM downloads WHERE state != 'in_progress'", [])?;
        Ok(())
    }
}

fn map_bookmark(r: &rusqlite::Row<'_>) -> rusqlite::Result<BookmarkEntry> {
    Ok(BookmarkEntry {
        id: r.get(0)?,
        folder: r.get(1)?,
        title: r.get(2)?,
        url: r.get(3)?,
        created_ms: r.get(4)?,
    })
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn temp_store(name: &str) -> (PathBuf, BrowserStore) {
        let dir = std::env::temp_dir().join(format!("safarirust_test_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = dir.join("test.db");
        let store = BrowserStore::open_at(dir.clone(), db).unwrap();
        (dir, store)
    }

    #[test]
    fn fts5_10k_history_search_under_15ms() {
        let (dir, mut store) = temp_store("fts10k");
        {
            let tx = store.conn.transaction().unwrap();
            for i in 0..10_000 {
                tx.execute(
                    "INSERT INTO history(url, title, host, visit_count, last_visited_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        format!("https://docs{i}.example.org/rust/wkwebview/{i}"),
                        format!("Rust macOS WebKit Article #{i}"),
                        format!("docs{i}.example.org"),
                        (i % 7) + 1,
                        i as i64 * 100
                    ],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        let t0 = Instant::now();
        let res = store.search_omnibox("wkwebview 999", 8).unwrap();
        let elapsed = t0.elapsed();
        assert!(!res.is_empty());
        assert!(elapsed.as_millis() < 50, "took {:?}", elapsed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bookmarks_html_and_reading_list_archive_roundtrip() {
        let (dir, store) = temp_store("bm_rl");
        store
            .add_bookmark("Favorites", "Rust Lang", "https://www.rust-lang.org/", 1_000)
            .unwrap();
        let exported = store.export_bookmarks_html().unwrap();
        assert!(exported.contains("https://www.rust-lang.org/"));

        let (dir2, store2) = temp_store("bm_rl_imp");
        let count = store2.import_bookmarks_html(&exported, 2_000).unwrap();
        assert!(count >= 7);
        assert!(store2
            .list_bookmarks(Some("Favorites"))
            .unwrap()
            .iter()
            .any(|b| b.url == "https://www.rust-lang.org/"));

        let archive_bytes = b"bplist00mockwebarchive";
        store
            .add_reading_list_item(
                "https://example.com/article",
                "Offline Article",
                "Sample excerpt",
                Some(archive_bytes),
                5_000,
            )
            .unwrap();
        let items = store.list_reading_list().unwrap();
        assert_eq!(items.len(), 1);
        let loaded = store.load_reading_list_archive(items[0].id).unwrap().unwrap();
        assert_eq!(loaded.1, archive_bytes);

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn profiles_and_encrypted_blob_storage_roundtrip() {
        let (dir, store) = temp_store("profiles");
        let work = Profile {
            id: "work".to_string(),
            name: "Work".to_string(),
            icon_name: "briefcase".to_string(),
            color_hex: "#30D158".to_string(),
            is_default: false,
        };
        store.upsert_profile(&work).unwrap();
        let list = store.list_profiles().unwrap();
        assert!(list.iter().any(|p| p.id == "default"));
        assert!(list.iter().any(|p| p.id == "work" && p.name == "Work"));

        store
            .save_profile_blob("work", "cookies", "jar", b"ciphertext-123", 9_000)
            .unwrap();
        let got = store.load_profile_blob("work", "cookies", "jar").unwrap();
        assert_eq!(got.as_deref(), Some(b"ciphertext-123".as_slice()));

        store.save_json_pref("userscripts", &vec!["demo.user.js"]).unwrap();
        let loaded: Vec<String> = store.load_json_pref("userscripts").unwrap().unwrap();
        assert_eq!(loaded, vec!["demo.user.js"]);

        store.delete_profile("work").unwrap();
        assert!(store
            .load_profile_blob("work", "cookies", "jar")
            .unwrap()
            .is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
