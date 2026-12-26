use serde::{Deserialize, Serialize};
use url::Url;

pub type WindowId = u64;
pub type TabId = u64;
pub type ProfileId = String;

pub const MAX_CLOSED_TABS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabLayoutMode {
    Separate,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidebarSection {
    Bookmarks,
    ReadingList,
    History,
    TabGroups,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReaderTheme {
    Light,
    Sepia,
    Gray,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PerSitePolicy {
    Ask,
    Allow,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PerSiteSettings {
    pub host: String,
    pub auto_play: PerSitePolicy,
    pub camera: PerSitePolicy,
    pub microphone: PerSitePolicy,
    pub screen_sharing: PerSitePolicy,
    pub location: PerSitePolicy,
    pub notifications: PerSitePolicy,
    pub popup_windows: PerSitePolicy,
    pub content_blockers_enabled: bool,
    pub page_zoom: f64,
    pub auto_reader: bool,
    pub downloads: PerSitePolicy,
    pub default_profile_id: Option<ProfileId>,
}

impl PerSiteSettings {
    pub fn for_host(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            auto_play: PerSitePolicy::Deny,
            camera: PerSitePolicy::Ask,
            microphone: PerSitePolicy::Ask,
            screen_sharing: PerSitePolicy::Ask,
            location: PerSitePolicy::Ask,
            notifications: PerSitePolicy::Ask,
            popup_windows: PerSitePolicy::Deny,
            content_blockers_enabled: true,
            page_zoom: 1.0,
            auto_reader: false,
            downloads: PerSitePolicy::Allow,
            default_profile_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub icon_name: String,
    pub color_hex: String,
    pub is_default: bool,
}

impl Profile {
    pub fn default_profile() -> Self {
        Self {
            id: "default".to_string(),
            name: "Personal".to_string(),
            icon_name: "person.crop.circle".to_string(),
            color_hex: "#0A84FF".to_string(),
            is_default: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserPreferences {
    pub tab_layout: TabLayoutMode,
    pub show_color_in_compact_tab_bar: bool,
    pub show_full_url: bool,
    pub show_favorites_bar: bool,
    pub show_status_bar: bool,
    pub preload_top_hit: bool,
    pub javascript_enabled: bool,
    pub content_blockers_enabled: bool,
    pub fraudulent_site_warning: bool,
    pub developer_menu_enabled: bool,
    pub minimum_font_size: f64,
    pub command_1_through_9_switches_tabs: bool,
    pub command_click_opens_in_new_tab: bool,
    pub make_new_tab_active: bool,
    pub hibernate_after_secs: u64,
    pub default_search_engine_template: String,
    #[serde(default = "default_reader_theme")]
    pub reader_theme: ReaderTheme,
    #[serde(default = "default_reader_font_size")]
    pub reader_font_size: u32,
    #[serde(default = "default_reader_font_family")]
    pub reader_font_family: String,
    #[serde(default = "default_active_profile_id")]
    pub active_profile_id: ProfileId,
}

fn default_reader_theme() -> ReaderTheme {
    ReaderTheme::Sepia
}

fn default_reader_font_size() -> u32 {
    19
}

fn default_reader_font_family() -> String {
    "serif".to_string()
}

fn default_active_profile_id() -> ProfileId {
    "default".to_string()
}

impl Default for BrowserPreferences {
    fn default() -> Self {
        Self {
            tab_layout: TabLayoutMode::Separate,
            show_color_in_compact_tab_bar: true,
            show_full_url: false,
            show_favorites_bar: true,
            show_status_bar: false,
            preload_top_hit: true,
            javascript_enabled: true,
            content_blockers_enabled: true,
            fraudulent_site_warning: true,
            developer_menu_enabled: true,
            minimum_font_size: 0.0,
            command_1_through_9_switches_tabs: true,
            command_click_opens_in_new_tab: true,
            make_new_tab_active: true,
            hibernate_after_secs: 600,
            default_search_engine_template: "https://duckduckgo.com/?q={query}".to_string(),
            reader_theme: default_reader_theme(),
            reader_font_size: default_reader_font_size(),
            reader_font_family: default_reader_font_family(),
            active_profile_id: default_active_profile_id(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabModel {
    pub id: TabId,
    pub profile_id: ProfileId,
    pub group_id: Option<String>,
    pub title: String,
    pub url: String,
    pub is_pinned: bool,
    pub is_private: bool,
    pub is_loading: bool,
    pub estimated_progress: f64,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub is_muted: bool,
    pub has_audio: bool,
    pub is_reader_active: bool,
    pub is_hibernated: bool,
    pub theme_color_hex: Option<String>,
    pub last_active_epoch_ms: u64,
    pub snapshot_png: Option<Vec<u8>>,
}

impl TabModel {
    pub fn new(id: TabId, profile_id: ProfileId, url: impl Into<String>, is_private: bool, now_ms: u64) -> Self {
        let u = url.into();
        Self {
            id,
            profile_id,
            group_id: None,
            title: display_title_for_url(&u),
            url: u,
            is_pinned: false,
            is_private,
            is_loading: false,
            estimated_progress: 0.0,
            can_go_back: false,
            can_go_forward: false,
            is_muted: false,
            has_audio: false,
            is_reader_active: false,
            is_hibernated: false,
            theme_color_hex: None,
            last_active_epoch_ms: now_ms,
            snapshot_png: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClosedTabEntry {
    pub url: String,
    pub title: String,
    pub profile_id: ProfileId,
    pub is_pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowModel {
    pub id: WindowId,
    pub profile_id: ProfileId,
    pub is_private: bool,
    pub automation_active: bool,
    pub sidebar_visible: bool,
    pub sidebar_section: SidebarSection,
    pub overview_visible: bool,
    pub find_bar_visible: bool,
    pub tabs: Vec<TabModel>,
    pub active_tab_id: Option<TabId>,
}

impl WindowModel {
    pub fn active_tab(&self) -> Option<&TabModel> {
        let id = self.active_tab_id?;
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabModel> {
        let id = self.active_tab_id?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }
}

#[derive(Debug, Default)]
pub struct BrowserEngine {
    next_window_id: WindowId,
    next_tab_id: TabId,
    pub prefs: BrowserPreferences,
    pub windows: Vec<WindowModel>,
    pub closed_tabs: Vec<ClosedTabEntry>,
    pub profiles: Vec<Profile>,
}

impl BrowserEngine {
    pub fn new(prefs: BrowserPreferences) -> Self {
        Self {
            next_window_id: 1,
            next_tab_id: 1,
            prefs,
            windows: Vec::new(),
            closed_tabs: Vec::new(),
            profiles: vec![Profile::default_profile()],
        }
    }

    pub fn create_window(&mut self, profile_id: ProfileId, initial_url: impl Into<String>, is_private: bool, now_ms: u64) -> (WindowId, TabId) {
        let wid = self.next_window_id;
        self.next_window_id += 1;
        let tid = self.next_tab_id;
        self.next_tab_id += 1;

        let tab = TabModel::new(tid, profile_id.clone(), initial_url, is_private, now_ms);
        self.windows.push(WindowModel {
            id: wid,
            profile_id,
            is_private,
            automation_active: false,
            sidebar_visible: false,
            sidebar_section: SidebarSection::Bookmarks,
            overview_visible: false,
            find_bar_visible: false,
            tabs: vec![tab],
            active_tab_id: Some(tid),
        });
        (wid, tid)
    }

    pub fn window(&self, wid: WindowId) -> Option<&WindowModel> {
        self.windows.iter().find(|w| w.id == wid)
    }

    pub fn window_mut(&mut self, wid: WindowId) -> Option<&mut WindowModel> {
        self.windows.iter_mut().find(|w| w.id == wid)
    }

    pub fn open_tab(&mut self, wid: WindowId, url: impl Into<String>, at_end: bool, activate: bool, now_ms: u64) -> Option<TabId> {
        let tid = self.next_tab_id;
        self.next_tab_id += 1;
        let win = self.window_mut(wid)?;
        let tab = TabModel::new(tid, win.profile_id.clone(), url, win.is_private, now_ms);
        if at_end {
            win.tabs.push(tab);
        } else if let Some(active_idx) = win.active_tab_id.and_then(|aid| win.tabs.iter().position(|t| t.id == aid)) {
            win.tabs.insert(active_idx + 1, tab);
        } else {
            win.tabs.push(tab);
        }
        if activate {
            win.active_tab_id = Some(tid);
        }
        Some(tid)
    }

    pub fn activate_tab(&mut self, wid: WindowId, tid: TabId, now_ms: u64) -> bool {
        let Some(win) = self.window_mut(wid) else {
            return false;
        };
        if let Some(tab) = win.tabs.iter_mut().find(|t| t.id == tid) {
            tab.last_active_epoch_ms = now_ms;
            tab.is_hibernated = false;
            win.active_tab_id = Some(tid);
            true
        } else {
            false
        }
    }

    pub fn select_tab_by_index(&mut self, wid: WindowId, one_based_index: usize, now_ms: u64) -> Option<TabId> {
        let tid = {
            let win = self.window(wid)?;
            if one_based_index == 9 {
                win.tabs.last().map(|t| t.id)
            } else {
                win.tabs.get(one_based_index.saturating_sub(1)).map(|t| t.id)
            }
        }?;
        self.activate_tab(wid, tid, now_ms);
        Some(tid)
    }

    pub fn select_relative_tab(&mut self, wid: WindowId, delta: isize, now_ms: u64) -> Option<TabId> {
        let tid = {
            let win = self.window(wid)?;
            if win.tabs.is_empty() {
                return None;
            }
            let idx = win.active_tab_id.and_then(|aid| win.tabs.iter().position(|t| t.id == aid)).unwrap_or(0) as isize;
            let next = (idx + delta).rem_euclid(win.tabs.len() as isize) as usize;
            Some(win.tabs[next].id)
        }?;
        self.activate_tab(wid, tid, now_ms);
        Some(tid)
    }

    pub fn close_tab(&mut self, wid: WindowId, tid: TabId, now_ms: u64) -> Option<ClosedTabEntry> {
        let closed_entry;
        let next_active: Option<TabId>;
        let private_win;
        {
            let win = self.window_mut(wid)?;
            let idx = win.tabs.iter().position(|t| t.id == tid)?;
            let removed = win.tabs.remove(idx);
            private_win = removed.is_private;
            closed_entry = ClosedTabEntry {
                url: removed.url,
                title: removed.title,
                profile_id: removed.profile_id,
                is_pinned: removed.is_pinned,
            };
            if win.active_tab_id == Some(tid) {
                next_active = if win.tabs.is_empty() {
                    None
                } else {
                    let pick = idx.min(win.tabs.len() - 1);
                    Some(win.tabs[pick].id)
                };
                win.active_tab_id = next_active;
            } else {
                next_active = win.active_tab_id;
            }
        }
        if let Some(aid) = next_active {
            if let Some(win) = self.window_mut(wid) {
                if let Some(t) = win.tabs.iter_mut().find(|t| t.id == aid) {
                    t.last_active_epoch_ms = now_ms;
                }
            }
        }
        if !private_win {
            self.push_closed_tab(closed_entry.clone());
        }
        Some(closed_entry)
    }

    fn push_closed_tab(&mut self, entry: ClosedTabEntry) {
        self.closed_tabs.push(entry);
        if self.closed_tabs.len() > MAX_CLOSED_TABS {
            let overflow = self.closed_tabs.len() - MAX_CLOSED_TABS;
            self.closed_tabs.drain(0..overflow);
        }
    }

    pub fn reopen_last_closed_tab(&mut self, wid: WindowId, now_ms: u64) -> Option<TabId> {
        let entry = self.closed_tabs.pop()?;
        let tid = self.open_tab(wid, entry.url, false, true, now_ms)?;
        if let Some(win) = self.window_mut(wid) {
            if let Some(tab) = win.tabs.iter_mut().find(|t| t.id == tid) {
                tab.title = entry.title;
                tab.is_pinned = entry.is_pinned;
            }
        }
        Some(tid)
    }

    pub fn close_other_tabs(&mut self, wid: WindowId, keep_tid: TabId) -> Vec<TabId> {
        let Some(win) = self.window_mut(wid) else {
            return Vec::new();
        };
        let mut closed_ids = Vec::new();
        let mut removed_entries = Vec::new();
        win.tabs.retain(|t| {
            if t.id == keep_tid || t.is_pinned {
                true
            } else {
                closed_ids.push(t.id);
                if !t.is_private {
                    removed_entries.push(ClosedTabEntry {
                        url: t.url.clone(),
                        title: t.title.clone(),
                        profile_id: t.profile_id.clone(),
                        is_pinned: false,
                    });
                }
                false
            }
        });
        win.active_tab_id = Some(keep_tid);
        for e in removed_entries {
            self.push_closed_tab(e);
        }
        closed_ids
    }

    pub fn toggle_pin_tab(&mut self, wid: WindowId, tid: TabId) {
        let Some(win) = self.window_mut(wid) else {
            return;
        };
        if let Some(pos) = win.tabs.iter().position(|t| t.id == tid) {
            win.tabs[pos].is_pinned = !win.tabs[pos].is_pinned;
            // Keep pinned tabs sorted to the left edge like Safari
            let mut pinned: Vec<TabModel> = win.tabs.iter().filter(|t| t.is_pinned).cloned().collect();
            let unpinned: Vec<TabModel> = win.tabs.iter().filter(|t| !t.is_pinned).cloned().collect();
            pinned.extend(unpinned);
            win.tabs = pinned;
        }
    }

    pub fn sort_tabs_by_title(&mut self, wid: WindowId) {
        let Some(win) = self.window_mut(wid) else { return };
        let mut pinned: Vec<TabModel> = win.tabs.iter().filter(|t| t.is_pinned).cloned().collect();
        let mut unpinned: Vec<TabModel> = win.tabs.iter().filter(|t| !t.is_pinned).cloned().collect();
        unpinned.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        pinned.extend(unpinned);
        win.tabs = pinned;
    }

    pub fn sort_tabs_by_website(&mut self, wid: WindowId) {
        let Some(win) = self.window_mut(wid) else { return };
        let mut pinned: Vec<TabModel> = win.tabs.iter().filter(|t| t.is_pinned).cloned().collect();
        let mut unpinned: Vec<TabModel> = win.tabs.iter().filter(|t| !t.is_pinned).cloned().collect();
        unpinned.sort_by(|a, b| display_host_for_url(&a.url).cmp(&display_host_for_url(&b.url)));
        pinned.extend(unpinned);
        win.tabs = pinned;
    }

    pub fn move_tab_to_new_window(&mut self, from_wid: WindowId, tid: TabId, now_ms: u64) -> Option<WindowId> {
        let (tab, is_private, profile_id) = {
            let win = self.window_mut(from_wid)?;
            if win.tabs.len() <= 1 {
                return None;
            }
            let idx = win.tabs.iter().position(|t| t.id == tid)?;
            let mut tab = win.tabs.remove(idx);
            tab.last_active_epoch_ms = now_ms;
            if win.active_tab_id == Some(tid) {
                win.active_tab_id = win.tabs.get(idx.min(win.tabs.len().saturating_sub(1))).map(|t| t.id);
            }
            (tab, win.is_private, win.profile_id.clone())
        };
        let new_wid = self.next_window_id;
        self.next_window_id += 1;
        self.windows.push(WindowModel {
            id: new_wid,
            profile_id,
            is_private,
            automation_active: false,
            sidebar_visible: false,
            sidebar_section: SidebarSection::Bookmarks,
            overview_visible: false,
            find_bar_visible: false,
            tabs: vec![tab],
            active_tab_id: Some(tid),
        });
        Some(new_wid)
    }

    pub fn merge_all_windows(&mut self, target_wid: WindowId) -> Vec<WindowId> {
        let mut merged_tabs = Vec::new();
        let mut closed_windows = Vec::new();
        let target_private = self.window(target_wid).map(|w| w.is_private).unwrap_or(false);

        let mut remaining = Vec::new();
        for w in self.windows.drain(..) {
            if w.id == target_wid || w.is_private != target_private {
                remaining.push(w);
            } else {
                closed_windows.push(w.id);
                merged_tabs.extend(w.tabs);
            }
        }
        self.windows = remaining;
        if let Some(target) = self.window_mut(target_wid) {
            target.tabs.extend(merged_tabs);
        }
        closed_windows
    }

    pub fn hibernatable_tab_ids(&self, now_ms: u64) -> Vec<(WindowId, TabId)> {
        let threshold_ms = self.prefs.hibernate_after_secs.saturating_mul(1000);
        if threshold_ms == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for w in &self.windows {
            for t in &w.tabs {
                if w.active_tab_id == Some(t.id) || t.is_hibernated || t.has_audio || t.url.starts_with("app://") {
                    continue;
                }
                if now_ms.saturating_sub(t.last_active_epoch_ms) >= threshold_ms {
                    out.push((w.id, t.id));
                }
            }
        }
        out
    }
}

pub fn normalize_user_input_to_url(input: &str, search_template: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "app://start".to_string();
    }
    if trimmed.starts_with("app://") || trimmed.starts_with("about:") || trimmed.starts_with("file://") {
        return trimmed.to_string();
    }
    if let Ok(parsed) = Url::parse(trimmed) {
        if matches!(parsed.scheme(), "http" | "https" | "file" | "app" | "data") {
            return parsed.to_string();
        }
    }
    let looks_like_host = !trimmed.contains(' ')
        && (trimmed.contains('.')
            || trimmed.starts_with("localhost")
            || trimmed.contains(':'));
    if looks_like_host {
        let candidate = if trimmed.starts_with("localhost") || trimmed.starts_with("127.0.0.1") || trimmed.starts_with("[::1]") {
            format!("http://{trimmed}")
        } else {
            format!("https://{trimmed}")
        };
        if let Ok(parsed) = Url::parse(&candidate) {
            return parsed.to_string();
        }
    }
    let encoded = urlencoding::encode(trimmed);
    search_template.replace("{query}", encoded.as_ref())
}

pub fn display_host_for_url(raw: &str) -> String {
    if raw == "app://start" {
        return String::new();
    }
    if let Ok(u) = Url::parse(raw) {
        if u.scheme() == "app" {
            return format!("app://{}", u.host_str().unwrap_or(""));
        }
        if let Some(host) = u.host_str() {
            return host.strip_prefix("www.").unwrap_or(host).to_string();
        }
    }
    raw.to_string()
}

pub fn display_title_for_url(raw: &str) -> String {
    match raw {
        "app://start" => "Start Page".to_string(),
        "app://history" => "History".to_string(),
        "app://reader" => "Reader".to_string(),
        _ => {
            let h = display_host_for_url(raw);
            if h.is_empty() { raw.to_string() } else { h }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_normalization_handles_urls_hosts_and_queries() {
        let tpl = "https://duckduckgo.com/?q={query}";
        assert_eq!(normalize_user_input_to_url("", tpl), "app://start");
        assert_eq!(normalize_user_input_to_url("apple.com", tpl), "https://apple.com/");
        assert_eq!(normalize_user_input_to_url("localhost:3000/test", tpl), "http://localhost:3000/test");
        assert_eq!(
            normalize_user_input_to_url("rust wkwebview macos", tpl),
            "https://duckduckgo.com/?q=rust%20wkwebview%20macos"
        );
    }

    #[test]
    fn tab_lifecycle_close_undo_pin_sort_and_merge() {
        let mut engine = BrowserEngine::new(BrowserPreferences::default());
        let (w1, t1) = engine.create_window("default".into(), "https://z.example.com", false, 100);
        let t2 = engine.open_tab(w1, "https://a.example.com", true, true, 200).unwrap();
        let t3 = engine.open_tab(w1, "https://m.example.com", false, false, 250).unwrap();

        engine.toggle_pin_tab(w1, t3);
        assert!(engine.window(w1).unwrap().tabs[0].is_pinned);

        engine.sort_tabs_by_website(w1);
        assert_eq!(engine.window(w1).unwrap().tabs[1].id, t2);
        assert_eq!(engine.window(w1).unwrap().tabs[2].id, t1);

        let closed = engine.close_other_tabs(w1, t2);
        assert_eq!(closed, vec![t1]); // pinned tab t3 preserved
        assert_eq!(engine.closed_tabs.len(), 1);

        let reopened = engine.reopen_last_closed_tab(w1, 300).unwrap();
        assert_eq!(engine.window(w1).unwrap().active_tab_id, Some(reopened));

        let w2 = engine.move_tab_to_new_window(w1, reopened, 400).unwrap();
        let merged_closed = engine.merge_all_windows(w1);
        assert_eq!(merged_closed, vec![w2]);
        assert_eq!(engine.windows.len(), 1);
    }

    #[test]
    fn hibernation_skips_active_audio_and_app_tabs() {
        let mut engine = BrowserEngine::new(BrowserPreferences::default());
        let (w1, t1) = engine.create_window("default".into(), "https://active.example.com", false, 0);
        let t2 = engine.open_tab(w1, "https://idle.example.com", true, false, 0).unwrap();
        let t3 = engine.open_tab(w1, "app://start", true, false, 0).unwrap();
        let t4 = engine.open_tab(w1, "https://audio.example.com", true, false, 0).unwrap();
        if let Some(tab4) = engine.window_mut(w1).unwrap().tabs.iter_mut().find(|t| t.id == t4) {
            tab4.has_audio = true;
        }
        let victims = engine.hibernatable_tab_ids(700_000);
        assert_eq!(victims, vec![(w1, t2)]);
        assert!(!victims.contains(&(w1, t1)));
        assert!(!victims.contains(&(w1, t3)));
        assert!(!victims.contains(&(w1, t4)));
    }
}
