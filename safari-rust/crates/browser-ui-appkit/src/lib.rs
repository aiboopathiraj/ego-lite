#![deny(unsafe_op_in_unsafe_fn)]

pub mod app_pages;
pub mod menu;
pub mod preferences;
pub mod window;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use browser_agent::{
    click_element_js, fill_element_js, AgentBridge, AgentResponse, PendingAgentRequest,
    SNAPSHOT_DOM_JS,
};
use browser_core::{
    normalize_user_input_to_url, BrowserEngine, BrowserPreferences, Profile, SidebarSection,
    TabLayoutMode, WindowId,
};
use browser_privacy::{
    default_webkit_blocker_json, parse_userscript, SafeBrowsingChecker, UserScriptEntry, VaultCrypto,
    USER_AGENT_PRESETS,
};
use browser_storage::BrowserStore;
use browser_webkit::{
    clear_default_website_data, clear_website_data_store, compile_content_rule_list,
    export_data_store_cookies, ProfileDataStorePool,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSImage, NSOpenPanel,
    NSSavePanel, NSWindow,
};
use objc2_foundation::{
    MainThreadMarker, NSData, NSNotification, NSObject, NSObjectProtocol, NSString, NSTimer,
};
use objc2_web_kit::WKContentRuleList;
use serde_json::{json, Value};

use preferences::PreferencesWindowController;
use window::BrowserWindowController;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/logo_256.png");

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct AppSharedState {
    pub engine: BrowserEngine,
    pub store: Rc<BrowserStore>,
    pub vault_crypto: Option<VaultCrypto>,
    pub safe_browsing: Rc<SafeBrowsingChecker>,
    pub content_rule_list: Option<Retained<WKContentRuleList>>,
    pub profile_stores: ProfileDataStorePool,
    pub restored_profiles: HashSet<String>,
    pub userscripts: Vec<UserScriptEntry>,
    pub windows: HashMap<WindowId, Retained<BrowserWindowController>>,
    pub prefs_window: Option<Retained<PreferencesWindowController>>,
    pub agent_bridge: Option<AgentBridge>,
    pub timer_tick: u64,
    pub initial_url: String,
    pub maintenance_timer: Option<Retained<NSTimer>>,
}

pub type SharedApp = Rc<RefCell<AppSharedState>>;

pub struct DelegateIvars {
    shared: SharedApp,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    pub struct BrowserAppDelegate;

    unsafe impl NSObjectProtocol for BrowserAppDelegate {}

    unsafe impl NSApplicationDelegate for BrowserAppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn application_did_finish_launching(&self, _notification: &NSNotification) {
            let mtm = self.mtm();
            let app = NSApplication::sharedApplication(mtm);
            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

            let icon_data = NSData::with_bytes(APP_ICON_PNG);
            if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &icon_data) {
                unsafe { app.setApplicationIconImage(Some(&icon)) };
            }

            let menu_bar = menu::build_safari_main_menu(mtm, self.as_ref());
            app.setMainMenu(Some(&menu_bar));

            let json = default_webkit_blocker_json();
            let shared_clone = self.ivars().shared.clone();
            compile_content_rule_list(mtm, "SafariRustDefaultBlockers", &json, move |rl_opt| {
                let mut st = shared_clone.borrow_mut();
                st.content_rule_list = rl_opt;
                let ctrls: Vec<Retained<BrowserWindowController>> =
                    st.windows.values().cloned().collect();
                drop(st);
                for c in ctrls {
                    c.reapply_content_blockers_to_tabs();
                }
            });

            let initial = self.ivars().shared.borrow().initial_url.clone();
            self.open_new_window_with_url(&initial, false);

            let target: &AnyObject = self.as_ref();
            let timer = unsafe {
                NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                    0.05,
                    target,
                    sel!(onMaintenanceTimer:),
                    None,
                    true,
                )
            };
            self.ivars().shared.borrow_mut().maintenance_timer = Some(timer);

            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window_closed(&self, _app: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn application_will_terminate(&self, _notification: &NSNotification) {
            persist_all_custom_profile_cookies(self.mtm(), &self.ivars().shared);
            let mut st = self.ivars().shared.borrow_mut();
            st.agent_bridge = None;
            let _ = st.store.save_preferences(&st.engine.prefs);
            let _ = st.store.save_json_pref("userscripts", &st.userscripts);
        }
    }

    impl BrowserAppDelegate {
        #[unsafe(method(onMaintenanceTimer:))]
        fn on_maintenance_timer(&self, _sender: Option<&AnyObject>) {
            let pending = {
                let st = self.ivars().shared.borrow();
                st.agent_bridge
                    .as_ref()
                    .map(|b| b.try_pop_all())
                    .unwrap_or_default()
            };
            for req in pending {
                self.dispatch_agent_request(req);
            }

            let tick = {
                let mut st = self.ivars().shared.borrow_mut();
                st.timer_tick = st.timer_tick.wrapping_add(1);
                st.timer_tick
            };
            if tick % 5 != 0 {
                return;
            }

            let ctrls: Vec<Retained<BrowserWindowController>> = {
                let st = self.ivars().shared.borrow();
                st.windows.values().cloned().collect()
            };
            for c in &ctrls {
                c.tick_loading_progress();
            }
            let victims = self.ivars().shared.borrow().engine.hibernatable_tab_ids(now_ms());
            for (wid, tid) in victims {
                let ctrl = self.ivars().shared.borrow().windows.get(&wid).cloned();
                if let Some(c) = ctrl {
                    c.hibernate_tab(tid);
                }
            }
        }

        #[unsafe(method(newWindow:))]
        fn new_window(&self, _sender: Option<&AnyObject>) {
            self.open_new_window_with_url("app://start", false);
        }

        #[unsafe(method(newPrivateWindow:))]
        fn new_private_window(&self, _sender: Option<&AnyObject>) {
            self.open_new_window_with_url("app://start", true);
        }

        #[unsafe(method(newTab:))]
        fn new_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.open_new_tab("app://start", false, true);
            }
        }

        #[unsafe(method(newTabAtEnd:))]
        fn new_tab_at_end(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.open_new_tab("app://start", true, true);
            }
        }

        #[unsafe(method(openLocation:))]
        fn open_location(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.focus_address_bar();
            }
        }

        #[unsafe(method(closeCurrentTab:))]
        fn close_current_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.close_active_tab();
            }
        }

        #[unsafe(method(closeOtherTabs:))]
        fn close_other_tabs(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.close_other_tabs();
            }
        }

        #[unsafe(method(reopenClosedTab:))]
        fn reopen_closed_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.reopen_last_closed_tab();
            }
        }

        #[unsafe(method(goBack:))]
        fn go_back(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.go_back();
            }
        }

        #[unsafe(method(goForward:))]
        fn go_forward(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.go_forward();
            }
        }

        #[unsafe(method(showStartPage:))]
        fn show_start_page(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.navigate_active_tab("app://start");
            }
        }

        #[unsafe(method(showHistoryPage:))]
        fn show_history_page(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.open_new_tab("app://history", false, true);
            }
        }

        #[unsafe(method(clearHistory:))]
        fn clear_history(&self, _sender: Option<&AnyObject>) {
            let ctrls: Vec<Retained<BrowserWindowController>> = {
                let st = self.ivars().shared.borrow();
                let _ = st.store.clear_history();
                st.windows.values().cloned().collect()
            };
            for c in ctrls {
                c.refresh_sidebar_and_favorites();
            }
        }

        #[unsafe(method(clearWebsiteData:))]
        fn clear_website_data(&self, _sender: Option<&AnyObject>) {
            clear_default_website_data(self.mtm(), || {
                tracing::info!("Cleared default WKWebsiteDataStore records");
            });
        }

        #[unsafe(method(showPerSiteSettings:))]
        fn show_per_site_settings(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.show_per_site_popover();
            }
        }

        #[unsafe(method(showDownloads:))]
        fn show_downloads(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.show_downloads_popover();
            }
        }

        #[unsafe(method(reloadWithoutContentBlockers:))]
        fn reload_without_content_blockers(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.reload_active_without_blockers();
            }
        }

        #[unsafe(method(addBookmark:))]
        fn add_bookmark(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.add_active_tab_bookmark();
            }
        }

        #[unsafe(method(addToReadingList:))]
        fn add_to_reading_list(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.add_active_tab_to_reading_list();
            }
        }

        #[unsafe(method(importBookmarksHtml:))]
        fn import_bookmarks_html(&self, _sender: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            if panel.runModal() == 1 {
                if let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) {
                    if let Ok(html) = std::fs::read_to_string(&path) {
                        let ctrls: Vec<Retained<BrowserWindowController>> = {
                            let st = self.ivars().shared.borrow();
                            let _ = st.store.import_bookmarks_html(&html, now_ms() as i64);
                            st.windows.values().cloned().collect()
                        };
                        for c in ctrls {
                            c.refresh_sidebar_and_favorites();
                        }
                    }
                }
            }
        }

        #[unsafe(method(exportBookmarksHtml:))]
        fn export_bookmarks_html(&self, _sender: Option<&AnyObject>) {
            let panel = NSSavePanel::savePanel(self.mtm());
            panel.setNameFieldStringValue(&NSString::from_str("SafariRust Bookmarks.html"));
            if panel.runModal() == 1 {
                if let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) {
                    if let Ok(html) = self.ivars().shared.borrow().store.export_bookmarks_html() {
                        let _ = std::fs::write(path, html);
                    }
                }
            }
        }

        #[unsafe(method(exportPdf:))]
        fn export_pdf(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                let panel = NSSavePanel::savePanel(self.mtm());
                panel.setNameFieldStringValue(&NSString::from_str("Page.pdf"));
                if panel.runModal() == 1 {
                    if let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) {
                        ctrl.export_active_tab_pdf(path);
                    }
                }
            }
        }

        #[unsafe(method(reloadPage:))]
        fn reload_page(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.reload(false);
            }
        }

        #[unsafe(method(reloadFromOrigin:))]
        fn reload_from_origin(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.reload(true);
            }
        }

        #[unsafe(method(stopLoading:))]
        fn stop_loading(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.stop_loading();
            }
        }

        #[unsafe(method(zoomIn:))]
        fn zoom_in(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.adjust_zoom(0.1);
            }
        }

        #[unsafe(method(zoomOut:))]
        fn zoom_out(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.adjust_zoom(-0.1);
            }
        }

        #[unsafe(method(zoomActualSize:))]
        fn zoom_actual_size(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.reset_zoom();
            }
        }

        #[unsafe(method(selectNextTab:))]
        fn select_next_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.select_relative_tab(1);
            }
        }

        #[unsafe(method(selectPreviousTab:))]
        fn select_previous_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.select_relative_tab(-1);
            }
        }

        #[unsafe(method(toggleTabLayout:))]
        fn toggle_tab_layout(&self, _sender: Option<&AnyObject>) {
            let ctrls: Vec<Retained<BrowserWindowController>> = {
                let mut st = self.ivars().shared.borrow_mut();
                st.engine.prefs.tab_layout = match st.engine.prefs.tab_layout {
                    TabLayoutMode::Separate => TabLayoutMode::Compact,
                    TabLayoutMode::Compact => TabLayoutMode::Separate,
                };
                let _ = st.store.save_preferences(&st.engine.prefs);
                st.windows.values().cloned().collect()
            };
            for c in ctrls {
                c.sync_layout_change();
            }
        }

        #[unsafe(method(showPreferences:))]
        fn show_preferences(&self, _sender: Option<&AnyObject>) {
            self.open_preferences_pane(0);
        }

        #[unsafe(method(showProfilesSettings:))]
        fn show_profiles_settings(&self, _sender: Option<&AnyObject>) {
            self.open_preferences_pane(3);
        }

        #[unsafe(method(showAdvancedSettings:))]
        fn show_advanced_settings(&self, _sender: Option<&AnyObject>) {
            self.open_preferences_pane(5);
        }

        #[unsafe(method(showFindBanner:))]
        fn show_find_banner(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.show_find_banner();
            }
        }

        #[unsafe(method(findNextMatch:))]
        fn find_next_match(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.find_in_page(false);
            }
        }

        #[unsafe(method(findPrevMatch:))]
        fn find_prev_match(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.find_in_page(true);
            }
        }

        #[unsafe(method(useSelectionForFind:))]
        fn use_selection_for_find(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.use_selection_for_find();
            }
        }

        #[unsafe(method(toggleReaderMode:))]
        fn toggle_reader_mode(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_reader_mode();
            }
        }

        #[unsafe(method(showReaderAppearance:))]
        fn show_reader_appearance(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.show_reader_appearance_popover();
            }
        }

        #[unsafe(method(toggleWebInspector:))]
        fn toggle_web_inspector(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.enable_and_notify_web_inspector();
            }
        }

        #[unsafe(method(emptyCaches:))]
        fn empty_caches(&self, _sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            clear_default_website_data(mtm, || {});
            let custom_stores: Vec<_> = {
                let st = self.ivars().shared.borrow();
                st.engine
                    .profiles
                    .iter()
                    .filter(|p| !p.is_default)
                    .map(|p| st.profile_stores.store_for_profile(mtm, &p.id, false))
                    .collect()
            };
            for store in custom_stores {
                clear_website_data_store(&store, || {});
            }
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.set_transient_status("WebKit caches cleared.");
            }
        }

        #[unsafe(method(toggleGlobalJavaScript:))]
        fn toggle_global_javascript(&self, _sender: Option<&AnyObject>) {
            let ctrls: Vec<Retained<BrowserWindowController>> = {
                let mut st = self.ivars().shared.borrow_mut();
                st.engine.prefs.javascript_enabled = !st.engine.prefs.javascript_enabled;
                let _ = st.store.save_preferences(&st.engine.prefs);
                st.windows.values().cloned().collect()
            };
            for c in ctrls {
                c.apply_global_preferences_to_tabs();
                c.reload(false);
            }
        }

        #[unsafe(method(selectUserAgentPreset:))]
        fn select_user_agent_preset(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender else { return };
            let tag: isize = unsafe { msg_send![item, tag] };
            if let (Some(ctrl), Some(preset)) = (
                self.focused_window_controller(),
                USER_AGENT_PRESETS.get(tag.max(0) as usize),
            ) {
                ctrl.set_window_user_agent(preset.user_agent);
                ctrl.set_transient_status(&format!("User Agent: {}", preset.label));
            }
        }

        #[unsafe(method(importUserscript:))]
        fn import_userscript(&self, _sender: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            if panel.runModal() == 1 {
                if let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) {
                    if let Ok(src) = std::fs::read_to_string(&path) {
                        let entry = parse_userscript(&src);
                        let ctrls: Vec<Retained<BrowserWindowController>> = {
                            let mut st = self.ivars().shared.borrow_mut();
                            st.userscripts.retain(|u| u.name != entry.name);
                            st.userscripts.push(entry);
                            let _ = st.store.save_json_pref("userscripts", &st.userscripts);
                            st.windows.values().cloned().collect()
                        };
                        for c in ctrls {
                            c.apply_global_preferences_to_tabs();
                        }
                    }
                }
            }
        }

        #[unsafe(method(handoffAutomation:))]
        fn handoff_automation(&self, _sender: Option<&AnyObject>) {
            let ctrls: Vec<Retained<BrowserWindowController>> =
                self.ivars().shared.borrow().windows.values().cloned().collect();
            for c in ctrls {
                c.set_automation_active(false);
            }
        }

        #[unsafe(method(toggleVisualTabOverview:))]
        fn toggle_visual_tab_overview(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_overview();
            }
        }

        #[unsafe(method(pinCurrentTab:))]
        fn pin_current_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_pin_active_tab();
            }
        }

        #[unsafe(method(muteCurrentTab:))]
        fn mute_current_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_mute_active_tab();
            }
        }

        #[unsafe(method(muteOtherTabs:))]
        fn mute_other_tabs(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.mute_other_tabs();
            }
        }

        #[unsafe(method(moveTabToNewWindow:))]
        fn move_tab_to_new_window(&self, _sender: Option<&AnyObject>) {
            let Some(src_ctrl) = self.focused_window_controller() else { return };
            let Some(moved) = src_ctrl.detach_active_tab_for_new_window() else { return };
            let (new_wid, tid, is_private, url) = moved;
            let mtm = self.mtm();
            let new_ctrl = BrowserWindowController::new(
                mtm,
                self.ivars().shared.clone(),
                new_wid,
                tid,
                is_private,
                &url,
            );
            new_ctrl.show();
            self.ivars().shared.borrow_mut().windows.insert(new_wid, new_ctrl);
        }

        #[unsafe(method(mergeAllWindows:))]
        fn merge_all_windows(&self, _sender: Option<&AnyObject>) {
            let Some(target_ctrl) = self.focused_window_controller() else { return };
            let target_wid = target_ctrl.window_id();
            let (closed_wids, new_tabs) = {
                let mut st = self.ivars().shared.borrow_mut();
                let before_len = st.engine.window(target_wid).map(|w| w.tabs.len()).unwrap_or(0);
                let closed = st.engine.merge_all_windows(target_wid);
                let added: Vec<(u64, bool, String)> = st
                    .engine
                    .window(target_wid)
                    .map(|w| {
                        w.tabs[before_len..]
                            .iter()
                            .map(|t| (t.id, t.is_private, t.url.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                (closed, added)
            };
            for wid in closed_wids {
                let old_ctrl = self.ivars().shared.borrow_mut().windows.remove(&wid);
                if let Some(c) = old_ctrl {
                    c.close_silent();
                }
            }
            target_ctrl.adopt_merged_tabs(new_tabs);
        }

        #[unsafe(method(hibernateInactiveTabs:))]
        fn hibernate_inactive_tabs(&self, _sender: Option<&AnyObject>) {
            let ctrls: Vec<Retained<BrowserWindowController>> = {
                self.ivars().shared.borrow().windows.values().cloned().collect()
            };
            for c in ctrls {
                c.hibernate_all_inactive();
            }
        }

        #[unsafe(method(sortTabsByTitle:))]
        fn sort_tabs_by_title(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.sort_tabs_by_title();
            }
        }

        #[unsafe(method(sortTabsByWebsite:))]
        fn sort_tabs_by_website(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.sort_tabs_by_website();
            }
        }

        #[unsafe(method(toggleFavoritesBar:))]
        fn toggle_favorites_bar(&self, _sender: Option<&AnyObject>) {
            let ctrls: Vec<Retained<BrowserWindowController>> = {
                let mut st = self.ivars().shared.borrow_mut();
                st.engine.prefs.show_favorites_bar = !st.engine.prefs.show_favorites_bar;
                let _ = st.store.save_preferences(&st.engine.prefs);
                st.windows.values().cloned().collect()
            };
            for c in ctrls {
                c.refresh_sidebar_and_favorites();
                c.sync_layout_change();
            }
        }

        #[unsafe(method(toggleSidebar:))]
        fn toggle_sidebar(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_sidebar(None);
            }
        }

        #[unsafe(method(showBookmarksSidebar:))]
        fn show_bookmarks_sidebar(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_sidebar(Some(SidebarSection::Bookmarks));
            }
        }

        #[unsafe(method(showReadingListSidebar:))]
        fn show_reading_list_sidebar(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_sidebar(Some(SidebarSection::ReadingList));
            }
        }

        #[unsafe(method(toggleStatusBar:))]
        fn toggle_status_bar(&self, _sender: Option<&AnyObject>) {
            if let Some(ctrl) = self.focused_window_controller() {
                ctrl.toggle_status_bar();
            }
        }

        #[unsafe(method(selectTabShortcut:))]
        fn select_tab_shortcut(&self, sender: Option<&AnyObject>) {
            if let (Some(ctrl), Some(item)) = (self.focused_window_controller(), sender) {
                let tag: isize = unsafe { msg_send![item, tag] };
                if (1..=9).contains(&tag) {
                    ctrl.select_tab_by_number(tag as usize);
                }
            }
        }
    }
);

impl BrowserAppDelegate {
    pub fn new(mtm: MainThreadMarker, shared: SharedApp) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { shared });
        unsafe { msg_send![super(this), init] }
    }

    pub fn open_new_window_with_url(&self, url: &str, is_private: bool) {
        let mtm = self.mtm();
        let (wid, tid) = {
            let mut st = self.ivars().shared.borrow_mut();
            let pid = if is_private {
                "default".to_string()
            } else if st
                .engine
                .profiles
                .iter()
                .any(|p| p.id == st.engine.prefs.active_profile_id)
            {
                st.engine.prefs.active_profile_id.clone()
            } else {
                "default".to_string()
            };
            st.engine.create_window(pid, url, is_private, now_ms())
        };
        let ctrl = BrowserWindowController::new(
            mtm,
            self.ivars().shared.clone(),
            wid,
            tid,
            is_private,
            url,
        );
        ctrl.show();
        self.ivars().shared.borrow_mut().windows.insert(wid, ctrl);
    }

    fn open_preferences_pane(&self, pane_idx: usize) {
        let mtm = self.mtm();
        let existing = self.ivars().shared.borrow().prefs_window.clone();
        let ctrl = if let Some(c) = existing {
            c
        } else {
            let c = PreferencesWindowController::new(mtm, self.ivars().shared.clone());
            self.ivars().shared.borrow_mut().prefs_window = Some(c.clone());
            c
        };
        ctrl.show_pane(pane_idx);
    }

    fn focused_window_controller(&self) -> Option<Retained<BrowserWindowController>> {
        let app = NSApplication::sharedApplication(self.mtm());
        let key_win: Option<Retained<NSWindow>> = app.keyWindow().or_else(|| app.mainWindow());
        let st = self.ivars().shared.borrow();
        if let Some(kw) = key_win {
            for ctrl in st.windows.values() {
                if Retained::as_ptr(&ctrl.ivars_window()) == Retained::as_ptr(&kw) {
                    return Some(ctrl.clone());
                }
            }
        }
        st.windows.values().next().cloned()
    }

    fn dispatch_agent_request(&self, pending: PendingAgentRequest) {
        let req_id = pending.request.id.clone();
        let method = pending.request.method.clone();
        let params = pending.request.params.clone();
        match method.as_str() {
            "status" => {
                let st = self.ivars().shared.borrow();
                let tab_count: usize = st.engine.windows.iter().map(|w| w.tabs.len()).sum();
                let any_auto = st.engine.windows.iter().any(|w| w.automation_active);
                let sock = st
                    .agent_bridge
                    .as_ref()
                    .map(|b| b.socket_path().display().to_string())
                    .unwrap_or_default();
                let payload = json!({
                    "active": true,
                    "pid": std::process::id(),
                    "socket_path": sock,
                    "automation_active": any_auto,
                    "window_count": st.engine.windows.len(),
                    "tab_count": tab_count,
                });
                drop(st);
                pending.respond(AgentResponse::ok(req_id, payload));
            }
            "list_tabs" => {
                let st = self.ivars().shared.borrow();
                let mut tabs = Vec::new();
                for w in &st.engine.windows {
                    for t in &w.tabs {
                        tabs.push(json!({
                            "window_id": w.id,
                            "tab_id": t.id,
                            "profile_id": t.profile_id,
                            "title": t.title,
                            "url": t.url,
                            "is_active": w.active_tab_id == Some(t.id),
                            "is_private": w.is_private,
                            "is_loading": t.is_loading,
                            "is_hibernated": t.is_hibernated,
                        }));
                    }
                }
                drop(st);
                pending.respond(AgentResponse::ok(req_id, json!({ "tabs": tabs })));
            }
            "new_tab" => {
                let raw_url = params.get("url").and_then(|v| v.as_str()).unwrap_or("app://start");
                let wid_opt = params.get("window_id").and_then(|v| v.as_u64());
                let target_ctrl = wid_opt
                    .and_then(|wid| self.ivars().shared.borrow().windows.get(&wid).cloned())
                    .or_else(|| self.focused_window_controller());
                let Some(ctrl) = target_ctrl else {
                    pending.respond(AgentResponse::err(req_id, "no open browser window"));
                    return;
                };
                let tpl = self
                    .ivars()
                    .shared
                    .borrow()
                    .engine
                    .prefs
                    .default_search_engine_template
                    .clone();
                let url = normalize_user_input_to_url(raw_url, &tpl);
                ctrl.set_automation_active(true);
                ctrl.open_new_tab(&url, true, true);
                let tid = self
                    .ivars()
                    .shared
                    .borrow()
                    .engine
                    .window(ctrl.window_id())
                    .and_then(|w| w.active_tab_id)
                    .unwrap_or(0);
                pending.respond(AgentResponse::ok(
                    req_id,
                    json!({ "window_id": ctrl.window_id(), "tab_id": tid, "url": url }),
                ));
            }
            "goto" => {
                let Some(raw_url) = params.get("url").and_then(|v| v.as_str()) else {
                    pending.respond(AgentResponse::err(req_id, "missing params.url"));
                    return;
                };
                let tid_opt = params.get("tab_id").and_then(|v| v.as_u64());
                let Some((ctrl, tid)) = self.resolve_ctrl_and_tab(tid_opt) else {
                    pending.respond(AgentResponse::err(req_id, "target tab not found"));
                    return;
                };
                let tpl = self
                    .ivars()
                    .shared
                    .borrow()
                    .engine
                    .prefs
                    .default_search_engine_template
                    .clone();
                let url = normalize_user_input_to_url(raw_url, &tpl);
                ctrl.set_automation_active(true);
                ctrl.navigate_tab(tid, &url);
                pending.respond(AgentResponse::ok(
                    req_id,
                    json!({ "window_id": ctrl.window_id(), "tab_id": tid, "url": url }),
                ));
            }
            "snapshot" => {
                let tid_opt = params.get("tab_id").and_then(|v| v.as_u64());
                let Some((ctrl, tid)) = self.resolve_ctrl_and_tab(tid_opt) else {
                    pending.respond(AgentResponse::err(req_id, "target tab not found"));
                    return;
                };
                ctrl.set_automation_active(true);
                let slot = Rc::new(RefCell::new(Some(pending)));
                let slot_err = slot.clone();
                let ok = ctrl.agent_eval_on_tab(Some(tid), SNAPSHOT_DOM_JS, move |res_opt| {
                    if let Some(p) = slot.borrow_mut().take() {
                        let id = p.request.id.clone();
                        match res_opt.and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                            Some(val) => p.respond(AgentResponse::ok(id, val)),
                            None => p.respond(AgentResponse::err(id, "snapshot JS returned empty")),
                        }
                    }
                });
                if !ok {
                    if let Some(p) = slot_err.borrow_mut().take() {
                        let id = p.request.id.clone();
                        p.respond(AgentResponse::err(id, "failed to evaluate snapshot JS"));
                    }
                }
            }
            "click" => {
                let Some(target) = params.get("target").and_then(|v| v.as_str()) else {
                    pending.respond(AgentResponse::err(req_id, "missing params.target"));
                    return;
                };
                let tid_opt = params.get("tab_id").and_then(|v| v.as_u64());
                let Some((ctrl, tid)) = self.resolve_ctrl_and_tab(tid_opt) else {
                    pending.respond(AgentResponse::err(req_id, "target tab not found"));
                    return;
                };
                ctrl.set_automation_active(true);
                let js = click_element_js(target);
                let slot = Rc::new(RefCell::new(Some(pending)));
                let slot_err = slot.clone();
                let ok = ctrl.agent_eval_on_tab(Some(tid), &js, move |res_opt| {
                    if let Some(p) = slot.borrow_mut().take() {
                        let id = p.request.id.clone();
                        match res_opt.as_deref() {
                            Some("ok") => p.respond(AgentResponse::ok(id, json!({ "clicked": true }))),
                            _ => p.respond(AgentResponse::err(id, "target element not found")),
                        }
                    }
                });
                if !ok {
                    if let Some(p) = slot_err.borrow_mut().take() {
                        let id = p.request.id.clone();
                        p.respond(AgentResponse::err(id, "failed to execute click"));
                    }
                }
            }
            "fill" => {
                let (Some(target), Some(value)) = (
                    params.get("target").and_then(|v| v.as_str()),
                    params.get("value").and_then(|v| v.as_str()),
                ) else {
                    pending.respond(AgentResponse::err(req_id, "missing params.target or params.value"));
                    return;
                };
                let tid_opt = params.get("tab_id").and_then(|v| v.as_u64());
                let Some((ctrl, tid)) = self.resolve_ctrl_and_tab(tid_opt) else {
                    pending.respond(AgentResponse::err(req_id, "target tab not found"));
                    return;
                };
                ctrl.set_automation_active(true);
                let js = fill_element_js(target, value);
                let slot = Rc::new(RefCell::new(Some(pending)));
                let slot_err = slot.clone();
                let ok = ctrl.agent_eval_on_tab(Some(tid), &js, move |res_opt| {
                    if let Some(p) = slot.borrow_mut().take() {
                        let id = p.request.id.clone();
                        match res_opt.as_deref() {
                            Some("ok") => p.respond(AgentResponse::ok(id, json!({ "filled": true }))),
                            _ => p.respond(AgentResponse::err(id, "target element not found")),
                        }
                    }
                });
                if !ok {
                    if let Some(p) = slot_err.borrow_mut().take() {
                        let id = p.request.id.clone();
                        p.respond(AgentResponse::err(id, "failed to execute fill"));
                    }
                }
            }
            "eval" => {
                let Some(script) = params.get("script").and_then(|v| v.as_str()) else {
                    pending.respond(AgentResponse::err(req_id, "missing params.script"));
                    return;
                };
                let tid_opt = params.get("tab_id").and_then(|v| v.as_u64());
                let Some((ctrl, tid)) = self.resolve_ctrl_and_tab(tid_opt) else {
                    pending.respond(AgentResponse::err(req_id, "target tab not found"));
                    return;
                };
                ctrl.set_automation_active(true);
                let slot = Rc::new(RefCell::new(Some(pending)));
                let slot_err = slot.clone();
                let ok = ctrl.agent_eval_on_tab(Some(tid), script, move |res_opt| {
                    if let Some(p) = slot.borrow_mut().take() {
                        let id = p.request.id.clone();
                        p.respond(AgentResponse::ok(id, json!({ "result": res_opt })));
                    }
                });
                if !ok {
                    if let Some(p) = slot_err.borrow_mut().take() {
                        let id = p.request.id.clone();
                        p.respond(AgentResponse::err(id, "failed to execute eval"));
                    }
                }
            }
            "close_tab" => {
                let tid_opt = params.get("tab_id").and_then(|v| v.as_u64());
                let Some((ctrl, tid)) = self.resolve_ctrl_and_tab(tid_opt) else {
                    pending.respond(AgentResponse::err(req_id, "target tab not found"));
                    return;
                };
                ctrl.close_tab(tid);
                pending.respond(AgentResponse::ok(req_id, json!({ "closed_tab_id": tid })));
            }
            "handoff" => {
                let wid_opt = params.get("window_id").and_then(|v| v.as_u64());
                let ctrls: Vec<Retained<BrowserWindowController>> = {
                    let st = self.ivars().shared.borrow();
                    if let Some(wid) = wid_opt {
                        st.windows.get(&wid).cloned().into_iter().collect()
                    } else {
                        st.windows.values().cloned().collect()
                    }
                };
                for c in ctrls {
                    c.set_automation_active(false);
                }
                pending.respond(AgentResponse::ok(req_id, json!({ "automation_active": false })));
            }
            "screenshot" => {
                let Some(chrome_path) = params.get("path").and_then(|v| v.as_str()).map(str::to_string) else {
                    pending.respond(AgentResponse::err(req_id, "missing params.path"));
                    return;
                };
                let page_path = params.get("page_path").and_then(|v| v.as_str()).map(str::to_string);
                let Some(ctrl) = self.focused_window_controller() else {
                    pending.respond(AgentResponse::err(req_id, "no open browser window"));
                    return;
                };
                let slot = Rc::new(RefCell::new(Some(pending)));
                ctrl.capture_window_pngs(move |res_opt| {
                    if let Some(p) = slot.borrow_mut().take() {
                        let id = p.request.id.clone();
                        match res_opt {
                            Some((chrome_bytes, page_bytes_opt, web_rect)) => {
                                let _ = std::fs::write(&chrome_path, &chrome_bytes);
                                if let (Some(ref pp), Some(ref pb)) = (&page_path, &page_bytes_opt) {
                                    let _ = std::fs::write(pp, pb);
                                }
                                p.respond(AgentResponse::ok(
                                    id,
                                    json!({
                                        "path": chrome_path,
                                        "page_path": page_path,
                                        "web_rect": web_rect,
                                        "has_page_snapshot": page_bytes_opt.is_some()
                                    }),
                                ));
                            }
                            None => p.respond(AgentResponse::err(id, "window snapshot failed")),
                        }
                    }
                });
            }
            other => {
                pending.respond(AgentResponse::err(req_id, format!("unknown method: {other}")));
            }
        }
    }

    fn resolve_ctrl_and_tab(
        &self,
        tid_opt: Option<u64>,
    ) -> Option<(Retained<BrowserWindowController>, u64)> {
        if let Some(tid) = tid_opt {
            let st = self.ivars().shared.borrow();
            for w in &st.engine.windows {
                if w.tabs.iter().any(|t| t.id == tid) {
                    if let Some(ctrl) = st.windows.get(&w.id) {
                        return Some((ctrl.clone(), tid));
                    }
                }
            }
            return None;
        }
        let ctrl = self.focused_window_controller()?;
        let tid = {
            let st = self.ivars().shared.borrow();
            st.engine
                .window(ctrl.window_id())
                .and_then(|w| w.active_tab_id)
        }?;
        Some((ctrl, tid))
    }
}

pub fn persist_all_custom_profile_cookies(mtm: MainThreadMarker, shared: &SharedApp) {
    let custom_profiles: Vec<(String, _)> = {
        let st = shared.borrow();
        if st.vault_crypto.is_none() {
            return;
        }
        st.engine
            .profiles
            .iter()
            .filter(|p| !p.is_default && p.id != "default")
            .map(|p| {
                let ds = st.profile_stores.store_for_profile(mtm, &p.id, false);
                (p.id.clone(), ds)
            })
            .collect()
    };
    for (pid, ds) in custom_profiles {
        let shared_c = shared.clone();
        export_data_store_cookies(&ds, move |cookies| {
            let st = shared_c.borrow();
            if let Some(ref crypto) = st.vault_crypto {
                if let Ok(sealed) = crypto.seal_json(&cookies) {
                    let _ = st
                        .store
                        .save_profile_blob(&pid, "cookies", "jar", &sealed, now_ms() as i64);
                }
            }
        });
    }
}

pub fn run_browser_app(initial_url: String) {
    let mtm = MainThreadMarker::new().expect("AppKit must run on the main thread");
    let store = Rc::new(BrowserStore::open_default().expect("Failed to open SafariRust SQLite store"));
    let prefs = store.load_preferences().unwrap_or_else(|_| BrowserPreferences::default());
    let profiles = store
        .list_profiles()
        .unwrap_or_else(|_| vec![Profile::default_profile()]);
    let userscripts: Vec<UserScriptEntry> = store
        .load_json_pref("userscripts")
        .ok()
        .flatten()
        .unwrap_or_default();
    let vault_crypto = VaultCrypto::load_or_create_machine_key(&store.data_dir).ok();
    let agent_bridge = AgentBridge::start_default().ok();
    let mut engine = BrowserEngine::new(prefs);
    engine.profiles = profiles;
    let shared = Rc::new(RefCell::new(AppSharedState {
        engine,
        store,
        vault_crypto,
        safe_browsing: Rc::new(SafeBrowsingChecker::with_defaults()),
        content_rule_list: None,
        profile_stores: ProfileDataStorePool::new(),
        restored_profiles: HashSet::new(),
        userscripts,
        windows: HashMap::new(),
        prefs_window: None,
        agent_bridge,
        timer_tick: 0,
        initial_url,
        maintenance_timer: None,
    }));
    let delegate = BrowserAppDelegate::new(mtm, shared);
    let app = NSApplication::sharedApplication(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
