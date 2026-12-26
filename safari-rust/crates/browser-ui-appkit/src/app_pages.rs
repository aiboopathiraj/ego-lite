use browser_core::{BrowserPreferences, ReaderTheme};
use browser_storage::BrowserStore;
use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct ReaderArticle {
    pub original_url: String,
    pub title: String,
    pub byline: String,
    pub blocks: Vec<ReaderBlock>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReaderBlock {
    pub tag: String,
    pub text: String,
}

#[derive(Debug, Deserialize)]
struct ExtractedPayload {
    title: Option<String>,
    byline: Option<String>,
    blocks: Option<Vec<ReaderBlock>>,
}

pub const READER_EXTRACT_JS: &str = r#"(function(){
  const root = document.querySelector('article, [role="main"], main, .post-content, .article-body') || document.body;
  if (!root) return JSON.stringify({title: document.title || '', byline: '', blocks: []});
  const titleEl = root.querySelector('h1') || document.querySelector('h1');
  const title = (titleEl ? titleEl.innerText : document.title || '').trim();
  const byEl = document.querySelector('meta[name="author"], [rel="author"], .byline, .author');
  const byline = byEl ? (byEl.content || byEl.innerText || '').trim() : '';
  const nodes = root.querySelectorAll('h1, h2, h3, p, blockquote, pre, li');
  const blocks = [];
  const seen = new Set();
  for (const el of nodes) {
    if (el.closest('nav, header, footer, aside, .sidebar, .ads, [role="navigation"]')) continue;
    const tag = el.tagName.toLowerCase();
    const text = (el.innerText || '').replace(/\s+/g, ' ').trim();
    if (text.length < (tag.startsWith('h') ? 3 : 24) || seen.has(text)) continue;
    seen.add(text);
    blocks.push({ tag, text });
    if (blocks.length >= 250) break;
  }
  return JSON.stringify({ title, byline, blocks });
})()"#;

pub fn parse_reader_json(original_url: &str, raw_json: &str) -> Option<ReaderArticle> {
    let payload: ExtractedPayload = serde_json::from_str(raw_json).ok()?;
    let blocks = payload.blocks.unwrap_or_default();
    if blocks.is_empty() {
        return None;
    }
    let title = payload
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| original_url.to_string());
    Some(ReaderArticle {
        original_url: original_url.to_string(),
        title,
        byline: payload.byline.unwrap_or_default(),
        blocks,
    })
}

pub fn render_app_url(store: &BrowserStore, raw_url: &str, blocked_count: usize) -> (String, Vec<u8>) {
    let prefs = store.load_preferences().unwrap_or_default();
    render_app_url_with_context(store, raw_url, blocked_count, &prefs, None)
}

pub fn render_app_url_with_context(
    store: &BrowserStore,
    raw_url: &str,
    blocked_count: usize,
    prefs: &BrowserPreferences,
    reader_article: Option<&ReaderArticle>,
) -> (String, Vec<u8>) {
    let route = raw_url.split('?').next().unwrap_or(raw_url);
    match route {
        "app://history" => ("text/html".to_string(), render_history_html(store).into_bytes()),
        "app://reader" => (
            "text/html".to_string(),
            render_reader_html(reader_article, prefs).into_bytes(),
        ),
        "app://error" => (
            "text/html".to_string(),
            browser_webkit::default_error_page_html(raw_url).into_bytes(),
        ),
        _ => (
            "text/html".to_string(),
            render_start_page_with_search(store, blocked_count, &prefs.default_search_engine_template)
                .into_bytes(),
        ),
    }
}

pub fn render_reader_html(article: Option<&ReaderArticle>, prefs: &BrowserPreferences) -> String {
    let (bg, fg, sub, card, border) = match prefs.reader_theme {
        ReaderTheme::Light => ("#ffffff", "#1d1d1f", "#6e6e73", "#f5f5f7", "rgba(0,0,0,0.08)"),
        ReaderTheme::Sepia => ("#f8f1e3", "#3b3022", "#7c6b54", "#efe5d2", "rgba(60,40,10,0.12)"),
        ReaderTheme::Gray => ("#464649", "#f2f2f7", "#c7c7cc", "#525256", "rgba(255,255,255,0.12)"),
        ReaderTheme::Dark => ("#161618", "#e5e5ea", "#98989d", "#242428", "rgba(255,255,255,0.12)"),
    };
    let font_stack = match prefs.reader_font_family.as_str() {
        "sans" => r#"-apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif"#,
        "mono" => r#""SF Mono", Menlo, Monaco, monospace"#,
        _ => r#""New York", Georgia, "Times New Roman", serif"#,
    };
    let font_size = prefs.reader_font_size.clamp(14, 30);

    let Some(art) = article else {
        return format!(
            r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>Reader</title></head>
<body style="background:{bg};color:{fg};font-family:{font_stack};padding:64px 28px;max-width:680px;margin:0 auto;">
<h2>Reader Mode Unavailable</h2>
<p>No article body could be extracted for this page.</p>
</body></html>"#
        );
    };

    let mut body_html = String::new();
    for blk in &art.blocks {
        let t = esc(&blk.text);
        match blk.tag.as_str() {
            "h1" | "h2" => body_html.push_str(&format!("<h2>{t}</h2>\n")),
            "h3" => body_html.push_str(&format!("<h3>{t}</h3>\n")),
            "blockquote" => body_html.push_str(&format!("<blockquote>{t}</blockquote>\n")),
            "pre" => body_html.push_str(&format!("<pre>{t}</pre>\n")),
            "li" => body_html.push_str(&format!("<p class=\"bullet\">&bull; {t}</p>\n")),
            _ => body_html.push_str(&format!("<p>{t}</p>\n")),
        }
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{} — Reader</title>
<style>
  body {{
    margin: 0; padding: 36px 28px 80px;
    background: {bg}; color: {fg};
    font-family: {font_stack};
    font-size: {font_size}px; line-height: 1.68;
  }}
  article {{ max-width: 700px; margin: 0 auto; }}
  .topbar {{
    display: flex; justify-content: space-between; align-items: center;
    padding: 10px 14px; margin-bottom: 28px; border-radius: 10px;
    background: {card}; border: 1px solid {border};
    font-family: -apple-system, BlinkMacSystemFont, sans-serif; font-size: 12px; color: {sub};
  }}
  .topbar a {{ color: #0a84ff; text-decoration: none; font-weight: 500; }}
  h1 {{ font-size: 1.85em; line-height: 1.22; margin: 0 0 10px; letter-spacing: -0.02em; }}
  .byline {{ font-size: 0.85em; color: {sub}; margin-bottom: 26px; }}
  h2, h3 {{ line-height: 1.3; margin-top: 1.6em; }}
  p {{ margin: 0 0 1.1em; }}
  p.bullet {{ padding-left: 14px; }}
  blockquote {{ margin: 1.2em 0; padding: 10px 18px; border-left: 3px solid #0a84ff; background: {card}; border-radius: 0 8px 8px 0; }}
  pre {{ padding: 14px; background: {card}; border: 1px solid {border}; border-radius: 8px; overflow-x: auto; font-size: 0.82em; }}
</style>
</head>
<body>
  <article>
    <div class="topbar">
      <span>Reader View</span>
      <a href="{}">Show Original Page</a>
    </div>
    <h1>{}</h1>
    <div class="byline">{}</div>
    {body_html}
  </article>
</body>
</html>"#,
        esc(&art.title),
        esc(&art.original_url),
        esc(&art.title),
        esc(&art.byline)
    )
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_start_page_html(store: &BrowserStore, blocked_count: usize) -> String {
    render_start_page_with_search(store, blocked_count, "https://duckduckgo.com/?q={query}")
}

fn tile_palette(seed: &str) -> (&'static str, &'static str) {
    const PALETTES: &[(&str, &str)] = &[
        ("#0A84FF", "#5E5CE6"),
        ("#32ADE6", "#007AFF"),
        ("#FF6B4A", "#FF2D55"),
        ("#34C759", "#00A86B"),
        ("#AF52DE", "#5856D6"),
        ("#FF9F0A", "#FF5E3A"),
        ("#FF375F", "#BF5AF2"),
        ("#30D158", "#0A84FF"),
    ];
    let mut hash: u64 = 14695981039346656037;
    for b in seed.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    PALETTES[(hash as usize) % PALETTES.len()]
}

pub fn render_start_page_with_search(
    store: &BrowserStore,
    blocked_count: usize,
    search_template: &str,
) -> String {
    let favorites = store.list_bookmarks(Some("Favorites")).unwrap_or_default();
    let history = store.list_history(8).unwrap_or_default();
    let reading = store.list_reading_list().unwrap_or_default();

    let mut fav_html = String::new();
    for b in favorites.iter().take(12) {
        let initial = b
            .title
            .chars()
            .next()
            .unwrap_or('W')
            .to_uppercase()
            .to_string();
        let (c1, c2) = tile_palette(&b.url);
        fav_html.push_str(&format!(
            "<a class=\"tile\" href=\"{}\"><div class=\"badge\" style=\"background:linear-gradient(145deg,{},{});\">{}</div><div class=\"label\">{}</div></a>",
            esc(&b.url),
            c1,
            c2,
            esc(&initial),
            esc(&b.title)
        ));
    }

    let mut recent_html = String::new();
    for h in history.iter().take(6) {
        let initial = h
            .title
            .chars()
            .next()
            .unwrap_or('W')
            .to_uppercase()
            .to_string();
        let (c1, c2) = tile_palette(&h.host);
        recent_html.push_str(&format!(
            "<a class=\"recent\" href=\"{}\"><div class=\"mini-badge\" style=\"background:linear-gradient(145deg,{},{});\">{}</div><div class=\"recent-meta\"><strong>{}</strong><span>{}</span></div></a>",
            esc(&h.url),
            c1,
            c2,
            esc(&initial),
            esc(&h.title),
            esc(&h.host)
        ));
    }
    if recent_html.is_empty() {
        recent_html.push_str("<div class=\"empty\">Websites you visit frequently will appear here.</div>");
    }

    let mut reading_html = String::new();
    for r in reading.iter().take(3) {
        reading_html.push_str(&format!(
            "<a class=\"rl-pill\" href=\"{}\"><strong>{}</strong><span>{}</span></a>",
            esc(&r.url),
            esc(&r.title),
            if r.archive_path.is_some() { "Available Offline" } else { "Saved Link" }
        ));
    }

    let compass_svg = r##"<svg viewBox="0 0 64 64" width="38" height="38" aria-hidden="true">
      <rect x="2" y="2" width="60" height="60" rx="14" fill="#f7f9fc" stroke="rgba(0,0,0,0.08)"/>
      <defs>
        <linearGradient id="dial" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="#2ad0ff"/>
          <stop offset="100%" stop-color="#0b69f5"/>
        </linearGradient>
      </defs>
      <circle cx="32" cy="32" r="23" fill="url(#dial)"/>
      <circle cx="32" cy="32" r="20.5" fill="none" stroke="rgba(255,255,255,0.45)" stroke-dasharray="1.4 3.2" stroke-width="2.2"/>
      <polygon points="45,19 34.5,34.5 29.5,29.5" fill="#ff3b30"/>
      <polygon points="19,45 29.5,29.5 34.5,34.5" fill="#ffffff"/>
      <circle cx="32" cy="32" r="2" fill="#e5eaf2"/>
    </svg>"##;

    let tpl_escaped = search_template.replace('\\', "\\\\").replace('"', "\\\"");

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Start Page</title>
<style>
  :root {{
    color-scheme: light dark;
    --bg: #eef2f7;
    --card: rgba(255,255,255,0.72);
    --card-hover: rgba(255,255,255,0.92);
    --text: #1d1d1f;
    --sub: #6e6e73;
    --border: rgba(0,0,0,0.08);
    --shadow: 0 8px 26px rgba(0,0,0,0.06);
  }}
  @media (prefers-color-scheme: dark) {{
    :root {{
      --bg: #15171c;
      --card: rgba(42,44,50,0.68);
      --card-hover: rgba(54,57,64,0.86);
      --text: #f5f5f7;
      --sub: #a1a1a6;
      --border: rgba(255,255,255,0.10);
      --shadow: 0 10px 30px rgba(0,0,0,0.28);
    }}
  }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0; min-height: 100vh;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "SF Pro Text", sans-serif;
    background:
      radial-gradient(ellipse 78% 58% at 15% 10%, rgba(42,208,255,0.20), transparent 56%),
      radial-gradient(ellipse 70% 55% at 86% 18%, rgba(11,105,245,0.18), transparent 54%),
      radial-gradient(ellipse 65% 50% at 50% 96%, rgba(94,92,230,0.12), transparent 55%),
      var(--bg);
    color: var(--text);
    display: flex; justify-content: center;
    padding: 42px 32px 64px;
  }}
  .container {{ width: min(860px, 100%); }}
  .hero {{
    display: flex; flex-direction: column; align-items: center; gap: 16px;
    margin-bottom: 34px;
  }}
  .brand {{
    display: flex; align-items: center; gap: 10px;
    font-size: 20px; font-weight: 600; letter-spacing: -0.02em;
  }}
  .search-wrap {{
    width: min(560px, 100%); position: relative;
  }}
  .search-input {{
    width: 100%; height: 42px; padding: 0 18px;
    border-radius: 12px; border: 1px solid var(--border);
    background: var(--card); color: var(--text);
    backdrop-filter: blur(22px); box-shadow: var(--shadow);
    font-size: 14px; outline: none; font-family: inherit;
    transition: border-color 0.15s ease, background 0.15s ease;
  }}
  .search-input:focus {{
    border-color: #0a84ff;
    background: var(--card-hover);
  }}
  h2 {{
    font-size: 17px; font-weight: 700; margin: 28px 0 13px;
    letter-spacing: -0.015em;
  }}
  .grid {{
    display: grid; grid-template-columns: repeat(auto-fill, minmax(104px, 1fr));
    gap: 18px 14px;
  }}
  .tile {{
    display: flex; flex-direction: column; align-items: center; gap: 8px;
    text-decoration: none; color: var(--text);
    padding: 6px 4px; border-radius: 14px;
    transition: transform 0.14s ease;
  }}
  .tile:hover {{ transform: translateY(-2px); }}
  .badge {{
    width: 64px; height: 64px; border-radius: 16px;
    display: flex; align-items: center; justify-content: center;
    font-size: 25px; font-weight: 700; color: #fff;
    box-shadow: 0 6px 16px rgba(0,0,0,0.14), inset 0 1px 0 rgba(255,255,255,0.28);
  }}
  .label {{
    font-size: 12px; font-weight: 500; text-align: center;
    white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 100%;
  }}
  .privacy-card {{
    padding: 16px 20px; border-radius: 14px;
    background: var(--card); border: 1px solid var(--border);
    backdrop-filter: blur(20px); box-shadow: var(--shadow);
    display: flex; align-items: center; gap: 16px; font-size: 13px; color: var(--sub);
  }}
  .privacy-card strong {{ color: var(--text); font-size: 14px; }}
  .recent-grid {{
    display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 12px;
  }}
  .recent {{
    text-decoration: none; color: var(--text);
    padding: 12px 14px; border-radius: 13px;
    background: var(--card); border: 1px solid var(--border);
    backdrop-filter: blur(18px); box-shadow: var(--shadow);
    display: flex; align-items: center; gap: 12px;
    transition: background 0.14s ease, transform 0.14s ease;
  }}
  .recent:hover {{ background: var(--card-hover); transform: translateY(-1px); }}
  .mini-badge {{
    width: 34px; height: 34px; border-radius: 9px; flex-shrink: 0;
    display: flex; align-items: center; justify-content: center;
    font-size: 14px; font-weight: 700; color: #fff;
  }}
  .recent-meta {{ min-width: 0; display: flex; flex-direction: column; gap: 2px; }}
  .recent strong {{ font-size: 13px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
  .recent span {{ font-size: 11px; color: var(--sub); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
  .rl-row {{ display: grid; grid-template-columns: repeat(auto-fill, minmax(250px, 1fr)); gap: 12px; }}
  .rl-pill {{
    text-decoration: none; color: var(--text); padding: 12px 14px; border-radius: 12px;
    background: var(--card); border: 1px solid var(--border);
    display: flex; flex-direction: column; gap: 3px;
  }}
  .rl-pill strong {{ font-size: 13px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
  .rl-pill span {{ font-size: 11px; color: #0a84ff; font-weight: 500; }}
  .empty {{ font-size: 13px; color: var(--sub); padding: 8px 0; }}
</style>
</head>
<body>
  <div class="container">
    <div class="hero">
      <div class="brand">{compass_svg}<span>SafariRust</span></div>
      <form class="search-wrap" id="start-search">
        <input class="search-input" id="start-q" type="search" placeholder="Search or enter website name" autocomplete="off">
      </form>
    </div>

    <h2>Favorites</h2>
    <div class="grid">{fav_html}</div>

    <h2>Privacy Report</h2>
    <div class="privacy-card">
      <svg viewBox="0 0 28 28" width="28" height="28" aria-hidden="true">
        <path d="M14 2L4 6v7c0 6.8 4.3 12.1 10 13.8C19.7 25.1 24 19.8 24 13V6L14 2z" fill="#0a84ff"/>
        <path d="M14 4.5v19.8c4.4-1.5 7.5-5.8 7.5-11.3V7.6L14 4.5z" fill="rgba(255,255,255,0.28)"/>
      </svg>
      <div>
        <strong>Native WebKit Content Blocking &amp; Safe Browsing Active</strong><br>
        {blocked_count} tracker {} armed across websites &bull; {} offline Reading List {} saved.
      </div>
    </div>

    {}
    <h2>Frequently Visited</h2>
    <div class="recent-grid">{recent_html}</div>
  </div>
  <script>
    document.getElementById('start-search').addEventListener('submit', function(e) {{
      e.preventDefault();
      var raw = (document.getElementById('start-q').value || '').trim();
      if (!raw) return;
      var tpl = "{tpl_escaped}";
      if (/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(raw)) {{
        location.href = raw;
      }} else if (!raw.includes(' ') && raw.includes('.')) {{
        location.href = 'https://' + raw;
      }} else {{
        location.href = tpl.replace('{{query}}', encodeURIComponent(raw));
      }}
    }});
  </script>
</body>
</html>"##,
        if blocked_count == 1 { "rule" } else { "rules" },
        reading.len(),
        if reading.len() == 1 { "item" } else { "items" },
        if reading_html.is_empty() {
            String::new()
        } else {
            format!("<h2>Reading List</h2><div class=\"rl-row\">{reading_html}</div>")
        }
    )
}

pub fn render_history_html(store: &BrowserStore) -> String {
    let entries = store.list_history(200).unwrap_or_default();
    let mut rows = String::new();
    for h in entries {
        rows.push_str(&format!(
            "<li><a href=\"{}\">{}</a> <span class=\"host\">{} ({} visits)</span></li>\n",
            esc(&h.url),
            esc(&h.title),
            esc(&h.host),
            h.visit_count
        ));
    }
    if rows.is_empty() {
        rows.push_str("<li class=\"empty\">No history items recorded yet.</li>");
    }
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>History</title>
<style>
  :root {{ color-scheme: light dark; font-family: -apple-system, BlinkMacSystemFont, sans-serif; }}
  body {{ margin: 0; padding: 36px 40px; max-width: 900px; margin-inline: auto; }}
  h1 {{ font-size: 22px; margin-bottom: 16px; }}
  ul {{ list-style: none; padding: 0; margin: 0; }}
  li {{ padding: 10px 12px; border-bottom: 1px solid rgba(128,128,128,0.18); display: flex; justify-content: space-between; gap: 12px; }}
  a {{ color: #0a84ff; text-decoration: none; font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
  .host {{ color: #888; font-size: 12px; flex-shrink: 0; }}
</style>
</head>
<body>
  <h1>History</h1>
  <ul>{rows}</ul>
</body>
</html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_json_parser_and_renderer_produce_clean_themes() {
        let json = r#"{
            "title": "Writing a Fast macOS Browser in Rust",
            "byline": "By Test Author",
            "blocks": [
                {"tag": "p", "text": "Pure AppKit plus WKWebView eliminates redundant renderer processes."},
                {"tag": "h2", "text": "Encrypted Profile Storage"}
            ]
        }"#;
        let art = parse_reader_json("https://example.com/post", json).unwrap();
        let mut prefs = BrowserPreferences::default();
        prefs.reader_theme = ReaderTheme::Dark;
        prefs.reader_font_family = "sans".to_string();
        prefs.reader_font_size = 21;
        let html = render_reader_html(Some(&art), &prefs);
        assert!(html.contains("#161618"));
        assert!(html.contains("font-size: 21px"));
        assert!(html.contains("Writing a Fast macOS Browser in Rust"));
        assert!(html.contains("Show Original Page"));
    }
}
