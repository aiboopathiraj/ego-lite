#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use browser_core::{
    display_host_for_url, display_title_for_url, normalize_user_input_to_url, PerSitePolicy,
    Profile, ReaderTheme, SidebarSection, TabId, TabLayoutMode, WindowId,
};
use browser_privacy::{SerializableCookie, UserScriptEntry};
use browser_storage::{DownloadRecord, SuggestionKind};
use browser_webkit::{
    export_data_store_cookies, hex_to_nscolor, import_data_store_cookies, reveal_file_in_finder,
    EventSink, NavigationPolicyDecision, PolicyChecker, RouteProvider, WebViewEvent,
    WebViewTabHost,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSAutoresizingMaskOptions,
    NSBackingStoreType, NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey,
    NSButton, NSCellImagePosition, NSColor, NSControlStateValueOn, NSControlTextEditingDelegate,
    NSFocusRingType, NSFont, NSImage, NSImageScaling, NSImageView, NSLineBreakMode, NSPopover,
    NSPopoverBehavior, NSScrollView, NSSegmentSwitchTracking, NSSegmentedControl, NSStackView,
    NSTextAlignment, NSTextField, NSTextFieldBezelStyle, NSTextFieldDelegate,
    NSUserInterfaceLayoutOrientation, NSView, NSViewController, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowDelegate,
    NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDictionary, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSRectEdge, NSSize, NSString,
};

use crate::{app_pages, now_ms, SharedApp};

const TOOLBAR_H: f64 = 52.0;
const TABSTRIP_H: f64 = 30.0;
const FAVBAR_H: f64 = 26.0;
const FINDBAR_H: f64 = 34.0;
const STATUSBAR_H: f64 = 22.0;
const SIDEBAR_W: f64 = 272.0;

pub struct WindowIvars {
    shared: SharedApp,
    window_id: WindowId,
    window: Retained<NSWindow>,
    root_view: Retained<NSView>,
    toolbar_bar: Retained<NSVisualEffectView>,
    toolbar_sep: Retained<NSView>,
    sidebar_divider: Retained<NSView>,
    compact_tab_strip: Retained<NSStackView>,
    tab_strip_bar: Retained<NSVisualEffectView>,
    tab_container: Retained<NSView>,
    tab_sep: Retained<NSView>,
    favorites_bar: Retained<NSVisualEffectView>,
    favorites_stack: Retained<NSStackView>,
    favorites_sep: Retained<NSView>,
    sidebar_view: Retained<NSVisualEffectView>,
    sidebar_scroll: Retained<NSScrollView>,
    sidebar_list: Retained<NSView>,
    sidebar_seg: Retained<NSSegmentedControl>,
    sidebar_add_btn: Retained<NSButton>,
    sidebar_sep: Retained<NSView>,
    address_capsule: Retained<NSView>,
    progress_fill: Retained<NSView>,
    web_container: Retained<NSView>,
    overview_backdrop: Retained<NSVisualEffectView>,
    overview_scroll: Retained<NSScrollView>,
    overview_grid: Retained<NSView>,
    status_label: Retained<NSTextField>,
    address_field: Retained<NSTextField>,
    sidebar_btn: Retained<NSButton>,
    back_btn: Retained<NSButton>,
    forward_btn: Retained<NSButton>,
    layout_btn: Retained<NSButton>,
    shield_btn: Retained<NSButton>,
    profile_btn: Retained<NSButton>,
    reader_btn: Retained<NSButton>,
    reload_btn: Retained<NSButton>,
    downloads_btn: Retained<NSButton>,
    overview_btn: Retained<NSButton>,
    new_tab_btn: Retained<NSButton>,
    find_bar: Retained<NSVisualEffectView>,
    find_field: Retained<NSTextField>,
    find_prev_btn: Retained<NSButton>,
    find_next_btn: Retained<NSButton>,
    find_case_btn: Retained<NSButton>,
    find_status_label: Retained<NSTextField>,
    find_done_btn: Retained<NSButton>,
    omnibox_popover: Retained<NSPopover>,
    omnibox_vc: Retained<NSViewController>,
    omnibox_urls: RefCell<Vec<String>>,
    info_popover: Retained<NSPopover>,
    info_vc: Retained<NSViewController>,
    download_paths: RefCell<Vec<String>>,
    profile_pop_ids: RefCell<Vec<String>>,
    sidebar_urls: RefCell<Vec<SidebarTarget>>,
    reader_articles: Rc<RefCell<HashMap<TabId, app_pages::ReaderArticle>>>,
    reader_backup_urls: RefCell<HashMap<TabId, String>>,
    custom_user_agent: RefCell<Option<String>>,
    hosts: RefCell<HashMap<TabId, WebViewTabHost>>,
    snapshots: RefCell<HashMap<TabId, Retained<NSImage>>>,
}

#[derive(Clone)]
enum SidebarTarget {
    Url(String),
    ReadingItem { id: i64, fallback_url: String },
    DeleteReading(i64),
    DeleteBookmark(String),
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = WindowIvars]
    pub struct BrowserWindowController;

    unsafe impl NSObjectProtocol for BrowserWindowController {}

    unsafe impl NSWindowDelegate for BrowserWindowController {
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            self.layout_subviews();
            if self.is_overview_visible() {
                self.rebuild_overview_cards();
            }
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            let wid = self.ivars().window_id;
            let mut st = self.ivars().shared.borrow_mut();
            st.engine.windows.retain(|w| w.id != wid);
            st.windows.remove(&wid);
        }
    }

    unsafe impl NSControlTextEditingDelegate for BrowserWindowController {
        #[unsafe(method(controlTextDidBeginEditing:))]
        fn control_text_did_begin_editing(&self, notification: &NSNotification) {
            if let Some(obj) = notification.object() {
                if Retained::as_ptr(&obj) == Retained::as_ptr(&self.ivars().address_field).cast() {
                    if let Some(layer) = self.ivars().address_capsule.layer() {
                        layer.setBorderWidth(1.5);
                        layer.setBorderColor(Some(&NSColor::controlAccentColor().CGColor()));
                    }
                    let full_url = {
                        let st = self.ivars().shared.borrow();
                        st.engine
                            .window(self.ivars().window_id)
                            .and_then(|w| w.active_tab())
                            .map(|t| t.url.clone())
                            .unwrap_or_default()
                    };
                    if !full_url.is_empty() && !full_url.starts_with("app://start") {
                        self.ivars()
                            .address_field
                            .setStringValue(&NSString::from_str(&full_url));
                        unsafe { self.ivars().address_field.selectText(None) };
                    }
                }
            }
        }

        #[unsafe(method(controlTextDidEndEditing:))]
        fn control_text_did_end_editing(&self, notification: &NSNotification) {
            if let Some(obj) = notification.object() {
                if Retained::as_ptr(&obj) == Retained::as_ptr(&self.ivars().address_field).cast() {
                    if let Some(layer) = self.ivars().address_capsule.layer() {
                        layer.setBorderWidth(0.75);
                        let border = NSColor::separatorColor().colorWithAlphaComponent(0.55);
                        layer.setBorderColor(Some(&border.CGColor()));
                    }
                    self.refresh_chrome();
                }
            }
        }

        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            if let Some(obj) = notification.object() {
                if Retained::as_ptr(&obj) == Retained::as_ptr(&self.ivars().find_field).cast() {
                    self.find_in_page(false);
                    return;
                }
            }
            self.update_omnibox_popover();
        }
    }

    unsafe impl NSTextFieldDelegate for BrowserWindowController {}

    impl BrowserWindowController {
        #[unsafe(method(onSidebarSegmentChanged:))]
        fn on_sidebar_segment_changed(&self, sender: Option<&AnyObject>) {
            let Some(seg) = sender else { return };
            let idx: isize = unsafe { msg_send![seg, selectedSegment] };
            let sec = match idx {
                1 => SidebarSection::ReadingList,
                2 => SidebarSection::History,
                _ => SidebarSection::Bookmarks,
            };
            self.set_sidebar_section(sec);
        }
        #[unsafe(method(findSubmitted:))]
        fn find_submitted(&self, _sender: Option<&AnyObject>) {
            self.find_in_page(false);
        }

        #[unsafe(method(onFindPrev:))]
        fn on_find_prev(&self, _sender: Option<&AnyObject>) {
            self.find_in_page(true);
        }

        #[unsafe(method(onFindNext:))]
        fn on_find_next(&self, _sender: Option<&AnyObject>) {
            self.find_in_page(false);
        }

        #[unsafe(method(onFindCaseToggle:))]
        fn on_find_case_toggle(&self, _sender: Option<&AnyObject>) {
            self.find_in_page(false);
        }

        #[unsafe(method(onFindDone:))]
        fn on_find_done(&self, _sender: Option<&AnyObject>) {
            self.hide_find_banner();
        }

        #[unsafe(method(onProfileClicked:))]
        fn on_profile_clicked(&self, _sender: Option<&AnyObject>) {
            self.show_profile_popover();
        }

        #[unsafe(method(onSelectProfilePopover:))]
        fn on_select_profile_popover(&self, sender: Option<&AnyObject>) {
            unsafe { self.ivars().info_popover.performClose(None) };
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let pid_opt = self
                .ivars()
                .profile_pop_ids
                .borrow()
                .get(tag.max(0) as usize)
                .cloned();
            if let Some(pid) = pid_opt {
                self.switch_window_profile(&pid);
            }
        }

        #[unsafe(method(onOpenProfilesManage:))]
        fn on_open_profiles_manage(&self, _sender: Option<&AnyObject>) {
            unsafe { self.ivars().info_popover.performClose(None) };
            let mtm = self.mtm();
            let existing = self.ivars().shared.borrow().prefs_window.clone();
            let ctrl = if let Some(c) = existing {
                c
            } else {
                let c = crate::preferences::PreferencesWindowController::new(
                    mtm,
                    self.ivars().shared.clone(),
                );
                self.ivars().shared.borrow_mut().prefs_window = Some(c.clone());
                c
            };
            ctrl.show_pane(3);
        }

        #[unsafe(method(onReaderClicked:))]
        fn on_reader_clicked(&self, _sender: Option<&AnyObject>) {
            let active_url = {
                let st = self.ivars().shared.borrow();
                st.engine
                    .window(self.ivars().window_id)
                    .and_then(|w| w.active_tab())
                    .map(|t| t.url.clone())
                    .unwrap_or_default()
            };
            if active_url.starts_with("app://reader") {
                self.show_reader_appearance_popover();
            } else {
                self.toggle_reader_mode();
            }
        }

        #[unsafe(method(onReaderThemeBtn:))]
        fn on_reader_theme_btn(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let theme = match tag {
                0 => ReaderTheme::Light,
                1 => ReaderTheme::Sepia,
                2 => ReaderTheme::Gray,
                _ => ReaderTheme::Dark,
            };
            {
                let mut st = self.ivars().shared.borrow_mut();
                st.engine.prefs.reader_theme = theme;
                let _ = st.store.save_preferences(&st.engine.prefs);
            }
            self.reload_if_reader_active();
        }

        #[unsafe(method(onReaderFontBtn:))]
        fn on_reader_font_btn(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let fam = match tag {
                1 => "sans",
                2 => "mono",
                _ => "serif",
            };
            {
                let mut st = self.ivars().shared.borrow_mut();
                st.engine.prefs.reader_font_family = fam.to_string();
                let _ = st.store.save_preferences(&st.engine.prefs);
            }
            self.reload_if_reader_active();
        }

        #[unsafe(method(onReaderSizeBtn:))]
        fn on_reader_size_btn(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            {
                let mut st = self.ivars().shared.borrow_mut();
                let cur = st.engine.prefs.reader_font_size as i32;
                let next = (cur + if tag > 0 { 2 } else { -2 }).clamp(14, 30) as u32;
                st.engine.prefs.reader_font_size = next;
                let _ = st.store.save_preferences(&st.engine.prefs);
            }
            self.reload_if_reader_active();
        }

        #[unsafe(method(onExitReaderBtn:))]
        fn on_exit_reader_btn(&self, _sender: Option<&AnyObject>) {
            unsafe { self.ivars().info_popover.performClose(None) };
            self.toggle_reader_mode();
        }

        #[unsafe(method(addressSubmitted:))]
        fn address_submitted(&self, _sender: Option<&AnyObject>) {
            unsafe { self.ivars().omnibox_popover.performClose(None) };
            let raw = self.ivars().address_field.stringValue().to_string();
            let tpl = self
                .ivars()
                .shared
                .borrow()
                .engine
                .prefs
                .default_search_engine_template
                .clone();
            let target_url = normalize_user_input_to_url(&raw, &tpl);
            self.navigate_active_tab(&target_url);
            self.focus_webview();
        }

        #[unsafe(method(onSuggestionClicked:))]
        fn on_suggestion_clicked(&self, sender: Option<&AnyObject>) {
            unsafe { self.ivars().omnibox_popover.performClose(None) };
            if let Some(btn) = sender {
                let idx: isize = unsafe { msg_send![btn, tag] };
                if idx >= 0 {
                    let url_opt = self.ivars().omnibox_urls.borrow().get(idx as usize).cloned();
                    if let Some(url) = url_opt {
                        self.navigate_active_tab(&url);
                        self.focus_webview();
                    }
                }
            }
        }

        #[unsafe(method(onShieldClicked:))]
        fn on_shield_clicked(&self, _sender: Option<&AnyObject>) {
            self.show_per_site_popover();
        }

        #[unsafe(method(onDownloadsClicked:))]
        fn on_downloads_clicked(&self, _sender: Option<&AnyObject>) {
            self.show_downloads_popover();
        }

        #[unsafe(method(onSiteSettingAction:))]
        fn on_site_setting_action(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let host = self.active_host();
            if host.is_empty() {
                return;
            }
            let mut reload_needed = false;
            {
                let st = self.ivars().shared.borrow();
                let mut cfg = st.store.load_per_site(&host).unwrap_or_else(|_| browser_core::PerSiteSettings::for_host(&host));
                match tag {
                    1 => {
                        cfg.content_blockers_enabled = !cfg.content_blockers_enabled;
                        reload_needed = true;
                    }
                    2 => {
                        reload_needed = true;
                        cfg.popup_windows = if cfg.popup_windows == PerSitePolicy::Allow {
                            PerSitePolicy::Deny
                        } else {
                            PerSitePolicy::Allow
                        };
                    }
                    3 => {
                        cfg.auto_play = match cfg.auto_play {
                            PerSitePolicy::Deny => PerSitePolicy::Ask,
                            PerSitePolicy::Ask => PerSitePolicy::Allow,
                            PerSitePolicy::Allow => PerSitePolicy::Deny,
                        };
                    }
                    4 => {
                        cfg.downloads = if cfg.downloads == PerSitePolicy::Allow {
                            PerSitePolicy::Ask
                        } else {
                            PerSitePolicy::Allow
                        };
                    }
                    5 => {
                        cfg.page_zoom = (cfg.page_zoom - 0.1).clamp(0.5, 3.0);
                        if let Some(tid) = self.active_tab_id() {
                            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                                h.set_page_zoom(cfg.page_zoom);
                            }
                        }
                    }
                    6 => {
                        cfg.page_zoom = (cfg.page_zoom + 0.1).clamp(0.5, 3.0);
                        if let Some(tid) = self.active_tab_id() {
                            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                                h.set_page_zoom(cfg.page_zoom);
                            }
                        }
                    }
                    7 => {
                        cfg.auto_reader = !cfg.auto_reader;
                    }
                    _ => {}
                }
                let _ = st.store.save_per_site(&cfg);
            }
            if reload_needed {
                self.reapply_content_blockers_to_tabs();
                self.reload(false);
            }
            self.show_per_site_popover();
        }

        #[unsafe(method(onReloadWithoutBlockersBtn:))]
        fn on_reload_without_blockers_btn(&self, _sender: Option<&AnyObject>) {
            unsafe { self.ivars().info_popover.performClose(None) };
            self.reload_active_without_blockers();
        }

        #[unsafe(method(onRevealDownload:))]
        fn on_reveal_download(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            if tag >= 0 {
                if let Some(path) = self.ivars().download_paths.borrow().get(tag as usize) {
                    reveal_file_in_finder(path);
                }
            }
        }

        #[unsafe(method(onClearDownloads:))]
        fn on_clear_downloads(&self, _sender: Option<&AnyObject>) {
            let _ = self.ivars().shared.borrow().store.clear_completed_downloads();
            self.show_downloads_popover();
        }

        #[unsafe(method(onBack:))]
        fn on_back(&self, _sender: Option<&AnyObject>) {
            self.go_back();
        }

        #[unsafe(method(onForward:))]
        fn on_forward(&self, _sender: Option<&AnyObject>) {
            self.go_forward();
        }

        #[unsafe(method(onSidebarBtnClicked:))]
        fn on_sidebar_btn_clicked(&self, _sender: Option<&AnyObject>) {
            self.toggle_sidebar(None);
        }

        #[unsafe(method(onSidebarTabBookmarks:))]
        fn on_sidebar_tab_bookmarks(&self, _sender: Option<&AnyObject>) {
            self.set_sidebar_section(SidebarSection::Bookmarks);
        }

        #[unsafe(method(onSidebarTabReadingList:))]
        fn on_sidebar_tab_reading_list(&self, _sender: Option<&AnyObject>) {
            self.set_sidebar_section(SidebarSection::ReadingList);
        }

        #[unsafe(method(onSidebarTabHistory:))]
        fn on_sidebar_tab_history(&self, _sender: Option<&AnyObject>) {
            self.set_sidebar_section(SidebarSection::History);
        }

        #[unsafe(method(onSidebarAddCurrent:))]
        fn on_sidebar_add_current(&self, _sender: Option<&AnyObject>) {
            let section = self
                .ivars()
                .shared
                .borrow()
                .engine
                .window(self.ivars().window_id)
                .map(|w| w.sidebar_section)
                .unwrap_or(SidebarSection::Bookmarks);
            match section {
                SidebarSection::ReadingList => self.add_active_tab_to_reading_list(),
                _ => self.add_active_tab_bookmark(),
            }
        }

        #[unsafe(method(onSidebarItemClicked:))]
        fn on_sidebar_item_clicked(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            if tag < 0 {
                return;
            }
            let target = self.ivars().sidebar_urls.borrow().get(tag as usize).cloned();
            match target {
                Some(SidebarTarget::Url(u)) => self.navigate_active_tab(&u),
                Some(SidebarTarget::ReadingItem { id, fallback_url }) => {
                    let archive = self
                        .ivars()
                        .shared
                        .borrow()
                        .store
                        .load_reading_list_archive(id)
                        .ok()
                        .flatten();
                    if let (Some((base_url, bytes)), Some(tid)) = (archive, self.active_tab_id()) {
                        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
                            host.load_webarchive_bytes(&bytes, &base_url);
                            return;
                        }
                    }
                    self.navigate_active_tab(&fallback_url);
                }
                Some(SidebarTarget::DeleteReading(id)) => {
                    let _ = self
                        .ivars()
                        .shared
                        .borrow()
                        .store
                        .remove_reading_list_item(id);
                    self.rebuild_sidebar_list();
                }
                Some(SidebarTarget::DeleteBookmark(url)) => {
                    let _ = self.ivars().shared.borrow().store.remove_bookmark(&url);
                    self.refresh_sidebar_and_favorites();
                }
                None => {}
            }
        }

        #[unsafe(method(onFavoriteUrlClicked:))]
        fn on_favorite_url_clicked(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let title_ns = unsafe { msg_send![btn, toolTip] };
            let opt: Option<Retained<NSString>> = title_ns;
            if let Some(url) = opt.map(|s| s.to_string()) {
                self.navigate_active_tab(&url);
            }
        }

        #[unsafe(method(onReloadStop:))]
        fn on_reload_stop(&self, _sender: Option<&AnyObject>) {
            let loading = self
                .ivars()
                .shared
                .borrow()
                .engine
                .window(self.ivars().window_id)
                .and_then(|w| w.active_tab())
                .map(|t| t.is_loading)
                .unwrap_or(false);
            if loading {
                self.stop_loading();
            } else {
                self.reload(false);
            }
        }

        #[unsafe(method(onNewTab:))]
        fn on_new_tab(&self, _sender: Option<&AnyObject>) {
            if self.is_overview_visible() {
                self.set_overview_visible(false);
            }
            self.open_new_tab("app://start", true, true);
        }

        #[unsafe(method(onTabClicked:))]
        fn on_tab_clicked(&self, sender: Option<&AnyObject>) {
            if let Some(btn) = sender {
                let tag: isize = unsafe { msg_send![btn, tag] };
                if tag > 0 {
                    if self.is_overview_visible() {
                        self.set_overview_visible(false);
                    }
                    self.activate_tab(tag as TabId);
                }
            }
        }

        #[unsafe(method(onTabCloseClicked:))]
        fn on_tab_close_clicked(&self, sender: Option<&AnyObject>) {
            if let Some(btn) = sender {
                let tag: isize = unsafe { msg_send![btn, tag] };
                if tag > 0 {
                    self.close_tab(tag as TabId);
                }
            }
        }

        #[unsafe(method(onTabMuteClicked:))]
        fn on_tab_mute_clicked(&self, sender: Option<&AnyObject>) {
            if let Some(btn) = sender {
                let tag: isize = unsafe { msg_send![btn, tag] };
                if tag > 0 {
                    self.toggle_mute_tab(tag as TabId);
                }
            }
        }

        #[unsafe(method(onToggleLayoutClicked:))]
        fn on_toggle_layout_clicked(&self, _sender: Option<&AnyObject>) {
            self.toggle_tab_layout_mode();
        }

        #[unsafe(method(onOverviewClicked:))]
        fn on_overview_clicked(&self, _sender: Option<&AnyObject>) {
            self.toggle_overview();
        }
    }
);

impl BrowserWindowController {
    pub fn new(
        mtm: MainThreadMarker,
        shared: SharedApp,
        window_id: WindowId,
        initial_tab_id: TabId,
        is_private: bool,
        initial_url: &str,
    ) -> Retained<Self> {
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1260.0, 800.0));
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe {
            window.setReleasedWhenClosed(false);
            window.setContentMinSize(NSSize::new(560.0, 380.0));
        }
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setTitle(&NSString::from_str(if is_private {
            "SafariRust — Private Browsing"
        } else {
            "SafariRust"
        }));
        if is_private {
            if let Some(dark) = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }) {
                window.setAppearance(Some(&dark));
            }
        }
        window.center();

        let root_view = window.contentView().expect("window has contentView");

        let toolbar_bar =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::ZERO);
        toolbar_bar.setMaterial(NSVisualEffectMaterial::Titlebar);
        toolbar_bar.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        toolbar_bar.setState(NSVisualEffectState::Active);
        toolbar_bar.setWantsLayer(true);

        let toolbar_sep = make_hairline_separator(mtm);
        let sidebar_divider = make_hairline_separator(mtm);

        let compact_tab_strip = NSStackView::initWithFrame(NSStackView::alloc(mtm), NSRect::ZERO);
        compact_tab_strip.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
        compact_tab_strip.setSpacing(4.0);

        let address_capsule = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        address_capsule.setWantsLayer(true);
        if let Some(layer) = address_capsule.layer() {
            layer.setCornerRadius(8.0);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(0.75);
            let bg = NSColor::controlBackgroundColor().colorWithAlphaComponent(0.45);
            let border = NSColor::separatorColor().colorWithAlphaComponent(0.55);
            layer.setBackgroundColor(Some(&bg.CGColor()));
            layer.setBorderColor(Some(&border.CGColor()));
        }

        let progress_fill = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        progress_fill.setWantsLayer(true);
        if let Some(layer) = progress_fill.layer() {
            layer.setBackgroundColor(Some(&NSColor::controlAccentColor().CGColor()));
        }
        progress_fill.setHidden(true);

        let tab_strip_bar =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::ZERO);
        tab_strip_bar.setMaterial(NSVisualEffectMaterial::HeaderView);
        tab_strip_bar.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        tab_strip_bar.setState(NSVisualEffectState::Active);
        let tab_container = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        let tab_sep = make_hairline_separator(mtm);
        tab_strip_bar.addSubview(&tab_container);
        tab_strip_bar.addSubview(&tab_sep);

        let favorites_bar =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::ZERO);
        favorites_bar.setMaterial(NSVisualEffectMaterial::HeaderView);
        favorites_bar.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        favorites_bar.setState(NSVisualEffectState::Active);
        let favorites_stack = NSStackView::initWithFrame(NSStackView::alloc(mtm), NSRect::ZERO);
        favorites_stack.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
        favorites_stack.setSpacing(12.0);
        let favorites_sep = make_hairline_separator(mtm);
        favorites_bar.addSubview(&favorites_stack);
        favorites_bar.addSubview(&favorites_sep);

        let sidebar_view =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::ZERO);
        sidebar_view.setMaterial(NSVisualEffectMaterial::Sidebar);
        sidebar_view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        sidebar_view.setState(NSVisualEffectState::Active);
        sidebar_view.setHidden(true);

        let seg_labels = NSArray::from_retained_slice(&[
            NSString::from_str("Bookmarks"),
            NSString::from_str("Reading List"),
            NSString::from_str("History"),
        ]);
        let sidebar_seg = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &seg_labels,
                NSSegmentSwitchTracking::SelectOne,
                None,
                None,
                mtm,
            )
        };
        sidebar_seg.setSelectedSegment(0);

        let sidebar_add_btn = make_text_button(mtm, "Add Bookmark");
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("plus"),
            None,
        ) {
            sidebar_add_btn.setImage(Some(&img));
            sidebar_add_btn.setImagePosition(NSCellImagePosition::ImageLeft);
        }
        let sidebar_sep = make_hairline_separator(mtm);
        let sidebar_scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
        sidebar_scroll.setHasVerticalScroller(true);
        sidebar_scroll.setDrawsBackground(false);
        let sidebar_list = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        sidebar_scroll.setDocumentView(Some(&sidebar_list));

        sidebar_view.addSubview(&sidebar_seg);
        sidebar_view.addSubview(&sidebar_add_btn);
        sidebar_view.addSubview(&sidebar_scroll);
        sidebar_view.addSubview(&sidebar_sep);

        let web_container = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        let status_label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        status_label.setFont(Some(&NSFont::systemFontOfSize(11.0)));

        let overview_backdrop =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::ZERO);
        overview_backdrop.setMaterial(NSVisualEffectMaterial::HUDWindow);
        overview_backdrop.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        overview_backdrop.setState(NSVisualEffectState::Active);
        overview_backdrop.setHidden(true);

        let overview_scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
        overview_scroll.setHasVerticalScroller(true);
        overview_scroll.setDrawsBackground(false);
        let overview_grid = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        overview_scroll.setDocumentView(Some(&overview_grid));
        overview_backdrop.addSubview(&overview_scroll);

        let sidebar_btn = make_symbol_button(mtm, "sidebar.leading", "Show Sidebar (Shift-Cmd-L)");
        let back_btn = make_symbol_button(mtm, "chevron.left", "Back (Cmd-[)");
        let forward_btn = make_symbol_button(mtm, "chevron.right", "Forward (Cmd-])");
        let layout_btn =
            make_symbol_button(mtm, "rectangle.topthird.inset.filled", "Compact / Separate Tabs");
        let shield_btn =
            make_symbol_button(mtm, "shield.lefthalf.filled", "Privacy & Website Settings");
        let profile_btn = make_symbol_button(mtm, "person.crop.circle", "Switch Profile");
        profile_btn.setImagePosition(NSCellImagePosition::ImageLeft);
        profile_btn.setFont(Some(&NSFont::systemFontOfSize(11.5)));
        let reader_btn = make_symbol_button(mtm, "doc.plaintext", "Reader Mode (Shift-Cmd-R) / Appearance");
        let reload_btn = make_symbol_button(mtm, "arrow.clockwise", "Reload Page (Cmd-R)");
        let downloads_btn = make_symbol_button(mtm, "arrow.down.circle", "Show Downloads (Opt-Cmd-L)");
        let overview_btn =
            make_symbol_button(mtm, "square.grid.2x2", "Show Tab Overview (Shift-Cmd-\\)");
        let new_tab_btn = make_symbol_button(mtm, "plus", "New Tab (Cmd-T)");

        let find_bar =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::ZERO);
        find_bar.setMaterial(NSVisualEffectMaterial::HeaderView);
        find_bar.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        find_bar.setState(NSVisualEffectState::Active);
        find_bar.setHidden(true);

        let find_field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        find_field.setPlaceholderString(Some(&NSString::from_str("Find on page…")));
        find_field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
        let find_prev_btn = make_symbol_button(mtm, "chevron.left", "Previous Match");
        let find_next_btn = make_symbol_button(mtm, "chevron.right", "Next Match");
        let find_case_btn = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &NSString::from_str("Match Case"),
                None,
                None,
                mtm,
            )
        };
        let find_status_label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        find_status_label.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        let find_done_btn = make_text_button(mtm, "Done");
        find_bar.addSubview(&find_field);
        find_bar.addSubview(&find_prev_btn);
        find_bar.addSubview(&find_next_btn);
        find_bar.addSubview(&find_case_btn);
        find_bar.addSubview(&find_status_label);
        find_bar.addSubview(&find_done_btn);

        let address_field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        address_field.setPlaceholderString(Some(&NSString::from_str(
            "Search or enter website name",
        )));
        address_field.setAlignment(NSTextAlignment::Center);
        address_field.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        address_field.setBezeled(false);
        address_field.setDrawsBackground(false);
        address_field.setFocusRingType(NSFocusRingType::None);
        address_field.setLineBreakMode(NSLineBreakMode::ByTruncatingHead);
        if let Some(cell) = address_field.cell() {
            cell.setSendsActionOnEndEditing(false);
        }

        let (omnibox_popover, omnibox_vc) = make_transient_popover(mtm, 520.0, 240.0);
        let (info_popover, info_vc) = make_transient_popover(mtm, 340.0, 300.0);

        address_capsule.addSubview(&shield_btn);
        address_capsule.addSubview(&reader_btn);
        address_capsule.addSubview(&address_field);
        address_capsule.addSubview(&reload_btn);
        address_capsule.addSubview(&progress_fill);

        toolbar_bar.addSubview(&sidebar_btn);
        toolbar_bar.addSubview(&sidebar_divider);
        toolbar_bar.addSubview(&back_btn);
        toolbar_bar.addSubview(&forward_btn);
        toolbar_bar.addSubview(&profile_btn);
        toolbar_bar.addSubview(&compact_tab_strip);
        toolbar_bar.addSubview(&address_capsule);
        toolbar_bar.addSubview(&layout_btn);
        toolbar_bar.addSubview(&downloads_btn);
        toolbar_bar.addSubview(&overview_btn);
        toolbar_bar.addSubview(&new_tab_btn);
        toolbar_bar.addSubview(&toolbar_sep);

        root_view.addSubview(&toolbar_bar);
        root_view.addSubview(&tab_strip_bar);
        root_view.addSubview(&favorites_bar);
        root_view.addSubview(&find_bar);
        root_view.addSubview(&sidebar_view);
        root_view.addSubview(&web_container);
        root_view.addSubview(&overview_backdrop);
        root_view.addSubview(&status_label);

        let ivars = WindowIvars {
            shared,
            window_id,
            window,
            root_view,
            toolbar_bar,
            toolbar_sep,
            sidebar_divider,
            compact_tab_strip,
            tab_strip_bar,
            tab_container,
            tab_sep,
            favorites_bar,
            favorites_stack,
            favorites_sep,
            sidebar_view,
            sidebar_scroll,
            sidebar_list,
            sidebar_seg,
            sidebar_add_btn,
            sidebar_sep,
            address_capsule,
            progress_fill,
            web_container,
            overview_backdrop,
            overview_scroll,
            overview_grid,
            status_label,
            address_field,
            sidebar_btn,
            back_btn,
            forward_btn,
            layout_btn,
            shield_btn,
            profile_btn,
            reader_btn,
            reload_btn,
            downloads_btn,
            overview_btn,
            new_tab_btn,
            find_bar,
            find_field,
            find_prev_btn,
            find_next_btn,
            find_case_btn,
            find_status_label,
            find_done_btn,
            omnibox_popover,
            omnibox_vc,
            omnibox_urls: RefCell::new(Vec::new()),
            info_popover,
            info_vc,
            download_paths: RefCell::new(Vec::new()),
            profile_pop_ids: RefCell::new(Vec::new()),
            sidebar_urls: RefCell::new(Vec::new()),
            reader_articles: Rc::new(RefCell::new(HashMap::new())),
            reader_backup_urls: RefCell::new(HashMap::new()),
            custom_user_agent: RefCell::new(None),
            hosts: RefCell::new(HashMap::new()),
            snapshots: RefCell::new(HashMap::new()),
        };
        let this = Self::alloc(mtm).set_ivars(ivars);
        let ctrl: Retained<Self> = unsafe { msg_send![super(this), init] };

        ctrl.ivars()
            .window
            .setDelegate(Some(ProtocolObject::from_ref(&*ctrl)));
        let target_obj: &AnyObject = ctrl.as_ref();
        unsafe {
            ctrl.ivars()
                .address_field
                .setDelegate(Some(ProtocolObject::from_ref(&*ctrl)));
            ctrl.ivars().address_field.setTarget(Some(target_obj));
            ctrl.ivars()
                .address_field
                .setAction(Some(sel!(addressSubmitted:)));
            ctrl.ivars().sidebar_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .sidebar_btn
                .setAction(Some(sel!(onSidebarBtnClicked:)));
            ctrl.ivars().sidebar_seg.setTarget(Some(target_obj));
            ctrl.ivars()
                .sidebar_seg
                .setAction(Some(sel!(onSidebarSegmentChanged:)));
            ctrl.ivars().sidebar_add_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .sidebar_add_btn
                .setAction(Some(sel!(onSidebarAddCurrent:)));
            ctrl.ivars().back_btn.setTarget(Some(target_obj));
            ctrl.ivars().back_btn.setAction(Some(sel!(onBack:)));
            ctrl.ivars().forward_btn.setTarget(Some(target_obj));
            ctrl.ivars().forward_btn.setAction(Some(sel!(onForward:)));
            ctrl.ivars().shield_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .shield_btn
                .setAction(Some(sel!(onShieldClicked:)));
            ctrl.ivars().profile_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .profile_btn
                .setAction(Some(sel!(onProfileClicked:)));
            ctrl.ivars().reader_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .reader_btn
                .setAction(Some(sel!(onReaderClicked:)));
            ctrl.ivars()
                .find_field
                .setDelegate(Some(ProtocolObject::from_ref(&*ctrl)));
            ctrl.ivars().find_field.setTarget(Some(target_obj));
            ctrl.ivars()
                .find_field
                .setAction(Some(sel!(findSubmitted:)));
            ctrl.ivars().find_prev_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .find_prev_btn
                .setAction(Some(sel!(onFindPrev:)));
            ctrl.ivars().find_next_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .find_next_btn
                .setAction(Some(sel!(onFindNext:)));
            ctrl.ivars().find_case_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .find_case_btn
                .setAction(Some(sel!(onFindCaseToggle:)));
            ctrl.ivars().find_done_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .find_done_btn
                .setAction(Some(sel!(onFindDone:)));
            ctrl.ivars().reload_btn.setTarget(Some(target_obj));
            ctrl.ivars().reload_btn.setAction(Some(sel!(onReloadStop:)));
            ctrl.ivars().downloads_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .downloads_btn
                .setAction(Some(sel!(onDownloadsClicked:)));
            ctrl.ivars().layout_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .layout_btn
                .setAction(Some(sel!(onToggleLayoutClicked:)));
            ctrl.ivars().overview_btn.setTarget(Some(target_obj));
            ctrl.ivars()
                .overview_btn
                .setAction(Some(sel!(onOverviewClicked:)));
            ctrl.ivars().new_tab_btn.setTarget(Some(target_obj));
            ctrl.ivars().new_tab_btn.setAction(Some(sel!(onNewTab:)));
        }

        ctrl.spawn_webview_for_tab(initial_tab_id, is_private, initial_url);
        ctrl.switch_visible_webview(initial_tab_id);
        ctrl.refresh_sidebar_and_favorites();
        ctrl.refresh_chrome();
        ctrl.layout_subviews();
        ctrl
    }

    pub fn window_id(&self) -> WindowId {
        self.ivars().window_id
    }

    pub fn ivars_window(&self) -> Retained<NSWindow> {
        self.ivars().window.clone()
    }

    pub fn show(&self) {
        self.ivars().window.makeKeyAndOrderFront(None);
    }

    pub fn close_silent(&self) {
        self.ivars().window.setDelegate(None);
        self.ivars().window.close();
    }

    pub fn focus_address_bar(&self) {
        let _ = self
            .ivars()
            .window
            .makeFirstResponder(Some(&self.ivars().address_field));
        unsafe { self.ivars().address_field.selectText(None) };
    }

    pub fn navigate_active_tab(&self, url: &str) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
                host.load_url(url);
            }
        }
    }

    fn active_host(&self) -> String {
        self.ivars()
            .shared
            .borrow()
            .engine
            .window(self.ivars().window_id)
            .and_then(|w| w.active_tab())
            .map(|t| display_host_for_url(&t.url))
            .unwrap_or_default()
    }

    fn focus_webview(&self) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
                let _ = self.ivars().window.makeFirstResponder(Some(&host.web_view));
            }
        }
    }

    fn active_tab_id(&self) -> Option<TabId> {
        self.ivars()
            .shared
            .borrow()
            .engine
            .window(self.ivars().window_id)
            .and_then(|w| w.active_tab_id)
    }

    fn is_overview_visible(&self) -> bool {
        self.ivars()
            .shared
            .borrow()
            .engine
            .window(self.ivars().window_id)
            .map(|w| w.overview_visible)
            .unwrap_or(false)
    }

    fn set_overview_visible(&self, visible: bool) {
        if let Some(w) = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .window_mut(self.ivars().window_id)
        {
            w.overview_visible = visible;
        }
        self.ivars().overview_backdrop.setHidden(!visible);
        if visible {
            self.capture_all_open_snapshots();
            self.layout_subviews();
            self.rebuild_overview_cards();
        }
    }

    fn spawn_webview_for_tab(&self, tab_id: TabId, is_private: bool, initial_url: &str) {
        let mtm = self.mtm();
        let wid = self.ivars().window_id;
        let weak_ctrl = self.retain_for_sink();
        let sink: EventSink = Rc::new(RefCell::new(Box::new(move |ev: WebViewEvent| {
            weak_ctrl.handle_webview_event(ev);
        })));
        let (
            profile_id,
            dev,
            min_font,
            global_blockers,
            rl_opt,
            store_ref,
            sb_ref,
            js_global,
            warn_global,
            data_store,
            userscripts,
            cookies_to_restore,
        ) = {
            let mut st = self.ivars().shared.borrow_mut();
            let pid = st
                .engine
                .window(wid)
                .map(|w| w.profile_id.clone())
                .unwrap_or_else(|| "default".to_string());
            let ds = st.profile_stores.store_for_profile(mtm, &pid, is_private);
            let mut pending_cookies: Option<Vec<SerializableCookie>> = None;
            if !is_private && pid != "default" && !st.restored_profiles.contains(&pid) {
                st.restored_profiles.insert(pid.clone());
                if let (Some(ref crypto), Ok(Some(blob))) =
                    (&st.vault_crypto, st.store.load_profile_blob(&pid, "cookies", "jar"))
                {
                    if let Ok(cookies) = crypto.open_json::<Vec<SerializableCookie>>(&blob) {
                        if !cookies.is_empty() {
                            pending_cookies = Some(cookies);
                        }
                    }
                }
            }
            (
                pid,
                st.engine.prefs.developer_menu_enabled,
                st.engine.prefs.minimum_font_size,
                st.engine.prefs.content_blockers_enabled,
                st.content_rule_list.clone(),
                st.store.clone(),
                st.safe_browsing.clone(),
                st.engine.prefs.javascript_enabled,
                st.engine.prefs.fraudulent_site_warning,
                ds,
                st.userscripts.clone(),
                pending_cookies,
            )
        };
        let _ = &profile_id;
        let host = WebViewTabHost::create_with_store(
            mtm,
            wid,
            tab_id,
            data_store.clone(),
            dev,
            min_font,
            sink,
        );
        if !js_global {
            host.set_javascript_enabled(false);
        }
        if let Some(ua) = self.ivars().custom_user_agent.borrow().as_deref() {
            host.set_custom_user_agent(Some(ua));
        }
        inject_userscripts_to_host(&host, &userscripts);

        let policy_checker: PolicyChecker = Rc::new(Box::new(move |nav_url: &str| {
            if warn_global && sb_ref.is_url_flagged(nav_url) {
                return NavigationPolicyDecision {
                    allow: false,
                    allow_javascript: false,
                    allow_popups: false,
                    upgrade_https: false,
                };
            }
            let h = display_host_for_url(nav_url);
            let per_site = if h.is_empty() {
                None
            } else {
                store_ref.load_per_site(&h).ok()
            };
            NavigationPolicyDecision {
                allow: true,
                allow_javascript: js_global,
                allow_popups: per_site
                    .as_ref()
                    .map(|p| p.popup_windows == PerSitePolicy::Allow)
                    .unwrap_or(false),
                upgrade_https: false,
            }
        }));
        host.set_policy_checker(policy_checker);

        let route_store = self.ivars().shared.borrow().store.clone();
        let route_shared = self.ivars().shared.clone();
        let route_articles = self.ivars().reader_articles.clone();
        let tracker_rule_count = browser_privacy::BUILTIN_TRACKER_RULES
            .lines()
            .filter(|l| {
                let t = l.trim();
                !t.is_empty() && !t.starts_with('!') && !t.starts_with('[')
            })
            .count();
        let route_provider: RouteProvider = Rc::new(Box::new(move |raw_url: &str| {
            let prefs = route_shared.borrow().engine.prefs.clone();
            let art_guard = route_articles.borrow();
            let art = art_guard.get(&tab_id);
            app_pages::render_app_url_with_context(
                &route_store,
                raw_url,
                tracker_rule_count,
                &prefs,
                art,
            )
        }));
        host.set_route_provider(route_provider);

        let site_host = display_host_for_url(initial_url);
        let site_cfg = self.ivars().shared.borrow().store.load_per_site(&site_host).ok();
        let blockers_on = global_blockers && site_cfg.as_ref().map(|c| c.content_blockers_enabled).unwrap_or(true);
        host.apply_content_rule_list(rl_opt.as_deref(), blockers_on);
        if let Some(cfg) = site_cfg {
            if (cfg.page_zoom - 1.0).abs() > 0.01 {
                host.set_page_zoom(cfg.page_zoom);
            }
        }

        host.web_view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        self.ivars().hosts.borrow_mut().insert(tab_id, host);
        if let Some(cookies) = cookies_to_restore {
            let weak_ctrl = self.retain_for_sink();
            let initial_owned = initial_url.to_string();
            import_data_store_cookies(&data_store, &cookies, move || {
                if let Some(h) = weak_ctrl.ivars().hosts.borrow().get(&tab_id) {
                    h.load_url(&initial_owned);
                }
            });
        } else if let Some(h) = self.ivars().hosts.borrow().get(&tab_id) {
            h.load_url(initial_url);
        }
    }

    pub fn reapply_content_blockers_to_tabs(&self) {
        let (global_blockers, rl_opt, store_ref) = {
            let st = self.ivars().shared.borrow();
            (
                st.engine.prefs.content_blockers_enabled,
                st.content_rule_list.clone(),
                st.store.clone(),
            )
        };
        let hosts = self.ivars().hosts.borrow();
        for host in hosts.values() {
            let h = display_host_for_url(&host.current_url());
            let enabled = global_blockers
                && store_ref
                    .load_per_site(&h)
                    .map(|c| c.content_blockers_enabled)
                    .unwrap_or(true);
            host.apply_content_rule_list(rl_opt.as_deref(), enabled);
        }
    }

    pub fn reload_active_without_blockers(&self) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
                host.apply_content_rule_list(None, false);
                host.reload();
            }
        }
    }

    fn retain_for_sink(&self) -> Retained<Self> {
        unsafe { Retained::retain(self as *const Self as *mut Self) }.unwrap()
    }

    fn handle_webview_event(&self, ev: WebViewEvent) {
        match ev {
            WebViewEvent::Started {
                window_id,
                tab_id,
                url,
            } => {
                if let Some(w) = self.ivars().shared.borrow_mut().engine.window_mut(window_id) {
                    if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tab_id) {
                        t.is_loading = true;
                        t.estimated_progress = 0.15;
                        t.url = url;
                    }
                }
                self.refresh_chrome();
            }
            WebViewEvent::Committed {
                window_id,
                tab_id,
                url,
                title,
                can_go_back,
                can_go_forward,
            } => {
                if let Some(w) = self.ivars().shared.borrow_mut().engine.window_mut(window_id) {
                    if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tab_id) {
                        t.url = url.clone();
                        t.title = if !title.is_empty() {
                            title
                        } else {
                            display_title_for_url(&url)
                        };
                        t.can_go_back = can_go_back;
                        t.can_go_forward = can_go_forward;
                    }
                }
                self.refresh_chrome();
            }
            WebViewEvent::Finished {
                window_id,
                tab_id,
                url,
                title,
                can_go_back,
                can_go_forward,
                theme_color_hex,
            } => {
                let (muted, site_zoom, auto_reader) = {
                    let mut st = self.ivars().shared.borrow_mut();
                    let mut is_muted = false;
                    let mut priv_flag = false;
                    let mut out_title = title.clone();
                    if let Some(w) = st.engine.window_mut(window_id) {
                        priv_flag = w.is_private;
                        if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tab_id) {
                            t.is_loading = false;
                            t.estimated_progress = 1.0;
                            t.url = url.clone();
                            t.is_reader_active = url.starts_with("app://reader");
                            out_title = if title.is_empty() {
                                display_title_for_url(&url)
                            } else {
                                title
                            };
                            t.title = out_title.clone();
                            t.can_go_back = can_go_back;
                            t.can_go_forward = can_go_forward;
                            t.theme_color_hex = theme_color_hex;
                            is_muted = t.is_muted;
                        }
                    }
                    if !priv_flag {
                        let _ = st.store.record_visit(&url, &out_title, now_ms() as i64);
                    }
                    let site_cfg = st
                        .store
                        .load_per_site(&display_host_for_url(&url))
                        .ok();
                    let z = site_cfg.as_ref().map(|c| c.page_zoom).unwrap_or(1.0);
                    let ar = site_cfg.as_ref().map(|c| c.auto_reader).unwrap_or(false)
                        && (url.starts_with("http://") || url.starts_with("https://"))
                        && !url.starts_with("app://");
                    (is_muted, z, ar)
                };
                if let Some(host) = self.ivars().hosts.borrow().get(&tab_id) {
                    if muted {
                        host.set_muted(true);
                    }
                    if (host.page_zoom() - site_zoom).abs() > 0.01 {
                        host.set_page_zoom(site_zoom);
                    }
                }
                self.refresh_chrome();
                self.rebuild_sidebar_list();
                self.layout_subviews();
                if auto_reader && Some(tab_id) == self.active_tab_id() {
                    self.toggle_reader_mode();
                }
            }
            WebViewEvent::Failed {
                window_id,
                tab_id,
                url,
                message,
            }
            | WebViewEvent::BlockedNavigation {
                window_id,
                tab_id,
                url,
                reason: message,
            } => {
                if let Some(w) = self.ivars().shared.borrow_mut().engine.window_mut(window_id) {
                    if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tab_id) {
                        t.is_loading = false;
                        t.estimated_progress = 0.0;
                    }
                }
                if let Some(host) = self.ivars().hosts.borrow().get(&tab_id) {
                    let err_url = format!("app://error?target={}&msg={}", url, message);
                    host.load_url(&err_url);
                }
                self.refresh_chrome();
            }
            WebViewEvent::OpenNewTabRequested { window_id: _, url } => {
                self.open_new_tab(&url, false, true);
            }
            WebViewEvent::DownloadStarted {
                download_id,
                url,
                filename,
                dest_path,
                total_bytes,
            } => {
                let rec = DownloadRecord {
                    id: download_id,
                    url,
                    filename,
                    dest_path,
                    bytes_received: 0,
                    total_bytes,
                    state: "in_progress".to_string(),
                    created_ms: now_ms() as i64,
                };
                let _ = self.ivars().shared.borrow().store.upsert_download(&rec);
                self.show_downloads_popover();
            }
            WebViewEvent::DownloadFinished {
                download_id,
                dest_path,
            } => {
                let st = self.ivars().shared.borrow();
                if let Ok(mut list) = st.store.list_downloads(50) {
                    if let Some(rec) = list.iter_mut().find(|d| d.id == download_id) {
                        rec.state = "completed".to_string();
                        rec.dest_path = dest_path;
                        let _ = st.store.upsert_download(rec);
                    }
                }
                drop(st);
                if self.ivars().info_popover.isShown() {
                    self.show_downloads_popover();
                }
            }
            WebViewEvent::DownloadFailed {
                download_id,
                message: _,
            } => {
                let st = self.ivars().shared.borrow();
                if let Ok(mut list) = st.store.list_downloads(50) {
                    if let Some(rec) = list.iter_mut().find(|d| d.id == download_id) {
                        rec.state = "failed".to_string();
                        let _ = st.store.upsert_download(rec);
                    }
                }
            }
        }
    }

    pub fn show_per_site_popover(&self) {
        let mtm = self.mtm();
        let host = self.active_host();
        let display_host = if host.is_empty() {
            "Current Page".to_string()
        } else {
            host.clone()
        };
        let cfg = self
            .ivars()
            .shared
            .borrow()
            .store
            .load_per_site(&host)
            .unwrap_or_else(|_| browser_core::PerSiteSettings::for_host(&host));

        let view = self.ivars().info_vc.view();
        clear_subviews(&view);
        let w = 340.0;
        let h = 300.0;
        view.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w, h)));

        let header = NSTextField::labelWithString(
            &NSString::from_str(&format!("Settings for {display_host}")),
            mtm,
        );
        header.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        header.setFrame(NSRect::new(
            NSPoint::new(14.0, h - 32.0),
            NSSize::new(w - 28.0, 20.0),
        ));
        view.addSubview(&header);

        let target_obj: &AnyObject = self.as_ref();
        let rows: Vec<(isize, String)> = vec![
            (
                1,
                format!(
                    "Content Blockers: {}",
                    if cfg.content_blockers_enabled { "On" } else { "Off" }
                ),
            ),
            (
                2,
                format!("Pop-up Windows: {:?}", cfg.popup_windows),
            ),
            (3, format!("Auto-Play: {:?}", cfg.auto_play)),
            (4, format!("Downloads: {:?}", cfg.downloads)),
            (
                7,
                format!(
                    "Use Reader Automatically: {}",
                    if cfg.auto_reader { "On" } else { "Off" }
                ),
            ),
        ];
        for (i, (tag, text)) in rows.into_iter().enumerate() {
            let y = h - 68.0 - i as f64 * 32.0;
            let btn = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(&text),
                    Some(target_obj),
                    Some(sel!(onSiteSettingAction:)),
                    mtm,
                )
            };
            btn.setTag(tag);
            btn.setFrame(NSRect::new(
                NSPoint::new(14.0, y),
                NSSize::new(w - 28.0, 26.0),
            ));
            view.addSubview(&btn);
        }

        let zoom_pct = (cfg.page_zoom * 100.0).round() as i64;
        let zoom_lbl =
            NSTextField::labelWithString(&NSString::from_str(&format!("Page Zoom: {zoom_pct}%")), mtm);
        zoom_lbl.setFrame(NSRect::new(
            NSPoint::new(16.0, 62.0),
            NSSize::new(130.0, 20.0),
        ));
        let zoom_out = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("−"),
                Some(target_obj),
                Some(sel!(onSiteSettingAction:)),
                mtm,
            )
        };
        zoom_out.setTag(5);
        zoom_out.setFrame(NSRect::new(NSPoint::new(w - 96.0, 58.0), NSSize::new(36.0, 26.0)));
        let zoom_in = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("+"),
                Some(target_obj),
                Some(sel!(onSiteSettingAction:)),
                mtm,
            )
        };
        zoom_in.setTag(6);
        zoom_in.setFrame(NSRect::new(NSPoint::new(w - 52.0, 58.0), NSSize::new(36.0, 26.0)));

        let bypass = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Reload Without Content Blockers"),
                Some(target_obj),
                Some(sel!(onReloadWithoutBlockersBtn:)),
                mtm,
            )
        };
        bypass.setFrame(NSRect::new(
            NSPoint::new(14.0, 14.0),
            NSSize::new(w - 28.0, 28.0),
        ));

        view.addSubview(&zoom_lbl);
        view.addSubview(&zoom_out);
        view.addSubview(&zoom_in);
        view.addSubview(&bypass);

        self.ivars().info_popover.setContentSize(NSSize::new(w, h));
        self.ivars()
            .info_popover
            .showRelativeToRect_ofView_preferredEdge(
                self.ivars().shield_btn.bounds(),
                &self.ivars().shield_btn,
                NSRectEdge::MinY,
            );
    }

    pub fn show_downloads_popover(&self) {
        let mtm = self.mtm();
        let list = self
            .ivars()
            .shared
            .borrow()
            .store
            .list_downloads(12)
            .unwrap_or_default();
        let view = self.ivars().info_vc.view();
        clear_subviews(&view);
        let w = 360.0;
        let h = (list.len().max(1) as f64 * 36.0 + 78.0).min(360.0);
        view.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w, h)));

        let header = NSTextField::labelWithString(&NSString::from_str("Downloads"), mtm);
        header.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        header.setFrame(NSRect::new(
            NSPoint::new(14.0, h - 30.0),
            NSSize::new(140.0, 20.0),
        ));
        view.addSubview(&header);

        let target_obj: &AnyObject = self.as_ref();
        let clear_btn = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Clear"),
                Some(target_obj),
                Some(sel!(onClearDownloads:)),
                mtm,
            )
        };
        clear_btn.setFrame(NSRect::new(
            NSPoint::new(w - 74.0, h - 32.0),
            NSSize::new(60.0, 24.0),
        ));
        view.addSubview(&clear_btn);

        let mut paths = Vec::new();
        if list.is_empty() {
            let empty =
                NSTextField::labelWithString(&NSString::from_str("No recent downloads."), mtm);
            empty.setFrame(NSRect::new(
                NSPoint::new(14.0, h - 72.0),
                NSSize::new(w - 28.0, 20.0),
            ));
            view.addSubview(&empty);
        } else {
            for (i, d) in list.iter().enumerate() {
                let y = h - 72.0 - i as f64 * 34.0;
                if y < 8.0 {
                    break;
                }
                let btn = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str(&format!("{} ({})", d.filename, d.state)),
                        Some(target_obj),
                        Some(sel!(onRevealDownload:)),
                        mtm,
                    )
                };
                btn.setTag(paths.len() as isize);
                btn.setBordered(false);
                btn.setFrame(NSRect::new(
                    NSPoint::new(12.0, y),
                    NSSize::new(w - 24.0, 28.0),
                ));
                paths.push(d.dest_path.clone());
                view.addSubview(&btn);
            }
        }
        *self.ivars().download_paths.borrow_mut() = paths;
        self.ivars().info_popover.setContentSize(NSSize::new(w, h));
        self.ivars()
            .info_popover
            .showRelativeToRect_ofView_preferredEdge(
                self.ivars().downloads_btn.bounds(),
                &self.ivars().downloads_btn,
                NSRectEdge::MinY,
            );
    }

    pub fn add_active_tab_bookmark(&self) {
        let info = {
            let st = self.ivars().shared.borrow();
            st.engine
                .window(self.ivars().window_id)
                .and_then(|w| w.active_tab())
                .map(|t| (t.title.clone(), t.url.clone()))
        };
        if let Some((title, url)) = info {
            let _ = self
                .ivars()
                .shared
                .borrow()
                .store
                .add_bookmark("Favorites", &title, &url, now_ms() as i64);
            self.refresh_sidebar_and_favorites();
        }
    }

    pub fn add_active_tab_to_reading_list(&self) {
        let Some(tid) = self.active_tab_id() else { return };
        let info = {
            let st = self.ivars().shared.borrow();
            st.engine
                .window(self.ivars().window_id)
                .and_then(|w| w.active_tab())
                .map(|t| (t.title.clone(), t.url.clone()))
        };
        let Some((title, url)) = info else { return };
        if url.starts_with("app://") {
            return;
        }
        let weak = self.retain_for_sink();
        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
            host.create_web_archive_data(move |bytes_opt| {
                let _ = weak.ivars().shared.borrow().store.add_reading_list_item(
                    &url,
                    &title,
                    "Saved for offline reading",
                    bytes_opt.as_deref(),
                    now_ms() as i64,
                );
                weak.rebuild_sidebar_list();
            });
        }
    }

    pub fn export_active_tab_pdf(&self, dest_path: String) {
        let Some(tid) = self.active_tab_id() else { return };
        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
            host.create_pdf_data(move |pdf_opt| {
                if let Some(bytes) = pdf_opt {
                    let _ = std::fs::write(&dest_path, bytes);
                }
            });
        }
    }

    pub fn tick_loading_progress(&self) {
        let Some(tid) = self.active_tab_id() else { return };
        let (is_loading, prog) = {
            let host_prog = self
                .ivars()
                .hosts
                .borrow()
                .get(&tid)
                .map(|h| h.estimated_progress())
                .unwrap_or(0.0);
            let mut st = self.ivars().shared.borrow_mut();
            if let Some(t) = st
                .engine
                .window_mut(self.ivars().window_id)
                .and_then(|w| w.active_tab_mut())
            {
                if t.is_loading {
                    t.estimated_progress = host_prog;
                }
                (t.is_loading, t.estimated_progress)
            } else {
                (false, 0.0)
            }
        };
        if is_loading && prog > 0.0 && prog < 1.0 {
            let cap = self.ivars().address_capsule.frame();
            self.ivars().progress_fill.setHidden(false);
            self.ivars().progress_fill.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(cap.size.width * prog, 2.0),
            ));
        } else {
            self.ivars().progress_fill.setHidden(true);
        }
    }

    pub fn open_new_tab(&self, url: &str, at_end: bool, activate: bool) {
        let (tid, is_private) = {
            let mut st = self.ivars().shared.borrow_mut();
            let wid = self.ivars().window_id;
            let priv_flag = st.engine.window(wid).map(|w| w.is_private).unwrap_or(false);
            let Some(tid) = st.engine.open_tab(wid, url, at_end, activate, now_ms()) else {
                return;
            };
            (tid, priv_flag)
        };
        self.spawn_webview_for_tab(tid, is_private, url);
        if activate {
            self.switch_visible_webview(tid);
        }
        self.refresh_chrome();
        self.layout_subviews();
        if url == "app://start" && activate {
            self.focus_address_bar();
        }
    }

    pub fn activate_tab(&self, tid: TabId) {
        let is_private_and_url = {
            let mut st = self.ivars().shared.borrow_mut();
            let wid = self.ivars().window_id;
            if !st.engine.activate_tab(wid, tid, now_ms()) {
                return;
            }
            st.engine.window(wid).and_then(|w| {
                w.tabs
                    .iter()
                    .find(|t| t.id == tid)
                    .map(|t| (w.is_private, t.url.clone()))
            })
        };
        if !self.ivars().hosts.borrow().contains_key(&tid) {
            if let Some((is_private, url)) = is_private_and_url {
                self.spawn_webview_for_tab(tid, is_private, &url);
            }
        }
        self.switch_visible_webview(tid);
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn close_tab(&self, tid: TabId) {
        let (empty, next_active) = {
            let mut st = self.ivars().shared.borrow_mut();
            let wid = self.ivars().window_id;
            st.engine.close_tab(wid, tid, now_ms());
            let w = st.engine.window(wid);
            (
                w.map(|x| x.tabs.is_empty()).unwrap_or(true),
                w.and_then(|x| x.active_tab_id),
            )
        };
        self.ivars().snapshots.borrow_mut().remove(&tid);
        self.ivars().reader_articles.borrow_mut().remove(&tid);
        self.ivars().reader_backup_urls.borrow_mut().remove(&tid);
        if let Some(host) = self.ivars().hosts.borrow_mut().remove(&tid) {
            host.web_view.removeFromSuperview();
        }
        if empty {
            self.ivars().window.close();
            return;
        }
        if let Some(next_tid) = next_active {
            if !self.ivars().hosts.borrow().contains_key(&next_tid) {
                self.activate_tab(next_tid);
            } else {
                self.switch_visible_webview(next_tid);
            }
        }
        self.refresh_chrome();
        self.layout_subviews();
        if self.is_overview_visible() {
            self.rebuild_overview_cards();
        }
    }

    pub fn close_active_tab(&self) {
        if let Some(tid) = self.active_tab_id() {
            self.close_tab(tid);
        }
    }

    pub fn close_other_tabs(&self) {
        let Some(keep) = self.active_tab_id() else { return };
        let closed = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .close_other_tabs(self.ivars().window_id, keep);
        let mut hosts = self.ivars().hosts.borrow_mut();
        let mut snaps = self.ivars().snapshots.borrow_mut();
        for tid in closed {
            snaps.remove(&tid);
            if let Some(host) = hosts.remove(&tid) {
                host.web_view.removeFromSuperview();
            }
        }
        drop(hosts);
        drop(snaps);
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn reopen_last_closed_tab(&self) {
        let reopened = {
            let mut st = self.ivars().shared.borrow_mut();
            let wid = self.ivars().window_id;
            let tid = st.engine.reopen_last_closed_tab(wid, now_ms());
            tid.and_then(|t| {
                st.engine.window(wid).and_then(|w| {
                    w.tabs
                        .iter()
                        .find(|x| x.id == t)
                        .map(|x| (t, w.is_private, x.url.clone()))
                })
            })
        };
        if let Some((tid, priv_flag, url)) = reopened {
            self.spawn_webview_for_tab(tid, priv_flag, &url);
            self.switch_visible_webview(tid);
            self.refresh_chrome();
            self.layout_subviews();
        }
    }

    pub fn select_relative_tab(&self, delta: isize) {
        let tid = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .select_relative_tab(self.ivars().window_id, delta, now_ms());
        if let Some(id) = tid {
            self.activate_tab(id);
        }
    }

    pub fn select_tab_by_number(&self, num: usize) {
        let tid = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .select_tab_by_index(self.ivars().window_id, num, now_ms());
        if let Some(id) = tid {
            self.activate_tab(id);
        }
    }

    pub fn toggle_pin_active_tab(&self) {
        let Some(tid) = self.active_tab_id() else { return };
        self.ivars()
            .shared
            .borrow_mut()
            .engine
            .toggle_pin_tab(self.ivars().window_id, tid);
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn toggle_mute_active_tab(&self) {
        if let Some(tid) = self.active_tab_id() {
            self.toggle_mute_tab(tid);
        }
    }

    pub fn toggle_mute_tab(&self, tid: TabId) {
        let new_muted = {
            let mut st = self.ivars().shared.borrow_mut();
            let mut res = false;
            if let Some(w) = st.engine.window_mut(self.ivars().window_id) {
                if let Some(t) = w.tabs.iter_mut().find(|x| x.id == tid) {
                    t.is_muted = !t.is_muted;
                    res = t.is_muted;
                }
            }
            res
        };
        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
            host.set_muted(new_muted);
        }
        self.refresh_chrome();
    }

    pub fn mute_other_tabs(&self) {
        let Some(keep) = self.active_tab_id() else { return };
        let other_ids: Vec<TabId> = {
            let mut st = self.ivars().shared.borrow_mut();
            let mut ids = Vec::new();
            if let Some(w) = st.engine.window_mut(self.ivars().window_id) {
                for t in &mut w.tabs {
                    if t.id != keep {
                        t.is_muted = true;
                        ids.push(t.id);
                    }
                }
            }
            ids
        };
        let hosts = self.ivars().hosts.borrow();
        for tid in other_ids {
            if let Some(host) = hosts.get(&tid) {
                host.set_muted(true);
            }
        }
        drop(hosts);
        self.refresh_chrome();
    }

    pub fn detach_active_tab_for_new_window(&self) -> Option<(WindowId, TabId, bool, String)> {
        let tid = self.active_tab_id()?;
        let (new_wid, is_private, url, next_active) = {
            let mut st = self.ivars().shared.borrow_mut();
            let wid = self.ivars().window_id;
            let new_wid = st.engine.move_tab_to_new_window(wid, tid, now_ms())?;
            let w_new = st.engine.window(new_wid)?;
            let priv_flag = w_new.is_private;
            let url = w_new.tabs.first().map(|t| t.url.clone()).unwrap_or_default();
            let next_act = st.engine.window(wid).and_then(|w| w.active_tab_id);
            (new_wid, priv_flag, url, next_act)
        };
        self.ivars().snapshots.borrow_mut().remove(&tid);
        self.ivars().reader_articles.borrow_mut().remove(&tid);
        self.ivars().reader_backup_urls.borrow_mut().remove(&tid);
        if let Some(host) = self.ivars().hosts.borrow_mut().remove(&tid) {
            host.web_view.removeFromSuperview();
        }
        if let Some(next_tid) = next_active {
            self.activate_tab(next_tid);
        } else {
            self.refresh_chrome();
            self.layout_subviews();
        }
        Some((new_wid, tid, is_private, url))
    }

    pub fn adopt_merged_tabs(&self, added: Vec<(TabId, bool, String)>) {
        for (tid, is_private, url) in added {
            if !self.ivars().hosts.borrow().contains_key(&tid) {
                self.spawn_webview_for_tab(tid, is_private, &url);
            }
        }
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn hibernate_tab(&self, tid: TabId) {
        if self.active_tab_id() == Some(tid) {
            return;
        }
        if !self.ivars().hosts.borrow().contains_key(&tid) {
            return;
        }
        let weak = self.retain_for_sink();
        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
            host.take_snapshot(move |img_opt| {
                if let Some(img) = img_opt {
                    weak.ivars().snapshots.borrow_mut().insert(tid, img);
                }
            });
        }
        if let Some(host) = self.ivars().hosts.borrow_mut().remove(&tid) {
            host.web_view.removeFromSuperview();
        }
        if let Some(w) = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .window_mut(self.ivars().window_id)
        {
            if let Some(t) = w.tabs.iter_mut().find(|x| x.id == tid) {
                t.is_hibernated = true;
            }
        }
        self.refresh_chrome();
    }

    pub fn hibernate_all_inactive(&self) {
        let active = self.active_tab_id();
        let tids: Vec<TabId> = self
            .ivars()
            .hosts
            .borrow()
            .keys()
            .copied()
            .filter(|id| Some(*id) != active)
            .collect();
        for tid in tids {
            self.hibernate_tab(tid);
        }
    }

    pub fn sort_tabs_by_title(&self) {
        self.ivars()
            .shared
            .borrow_mut()
            .engine
            .sort_tabs_by_title(self.ivars().window_id);
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn sort_tabs_by_website(&self) {
        self.ivars()
            .shared
            .borrow_mut()
            .engine
            .sort_tabs_by_website(self.ivars().window_id);
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn toggle_tab_layout_mode(&self) {
        {
            let mut st = self.ivars().shared.borrow_mut();
            st.engine.prefs.tab_layout = match st.engine.prefs.tab_layout {
                TabLayoutMode::Separate => TabLayoutMode::Compact,
                TabLayoutMode::Compact => TabLayoutMode::Separate,
            };
            let _ = st.store.save_preferences(&st.engine.prefs);
        }
        self.sync_layout_change();
    }

    pub fn sync_layout_change(&self) {
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn toggle_overview(&self) {
        let next = !self.is_overview_visible();
        self.set_overview_visible(next);
    }

    pub fn toggle_sidebar(&self, section: Option<SidebarSection>) {
        {
            let mut st = self.ivars().shared.borrow_mut();
            if let Some(w) = st.engine.window_mut(self.ivars().window_id) {
                if let Some(sec) = section {
                    if w.sidebar_visible && w.sidebar_section == sec {
                        w.sidebar_visible = false;
                    } else {
                        w.sidebar_section = sec;
                        w.sidebar_visible = true;
                    }
                } else {
                    w.sidebar_visible = !w.sidebar_visible;
                }
            }
        }
        self.rebuild_sidebar_list();
        self.layout_subviews();
    }

    pub fn set_sidebar_section(&self, section: SidebarSection) {
        {
            let mut st = self.ivars().shared.borrow_mut();
            if let Some(w) = st.engine.window_mut(self.ivars().window_id) {
                w.sidebar_section = section;
                w.sidebar_visible = true;
            }
        }
        self.rebuild_sidebar_list();
        self.layout_subviews();
    }

    pub fn refresh_sidebar_and_favorites(&self) {
        self.rebuild_favorites_bar();
        self.rebuild_sidebar_list();
    }

    pub fn toggle_status_bar(&self) {
        {
            let mut st = self.ivars().shared.borrow_mut();
            st.engine.prefs.show_status_bar = !st.engine.prefs.show_status_bar;
            let _ = st.store.save_preferences(&st.engine.prefs);
        }
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn set_transient_status(&self, msg: &str) {
        self.ivars().status_label.setHidden(false);
        self.ivars()
            .status_label
            .setStringValue(&NSString::from_str(msg));
    }

    pub fn show_find_banner(&self) {
        if let Some(w) = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .window_mut(self.ivars().window_id)
        {
            w.find_bar_visible = true;
        }
        self.layout_subviews();
        let _ = self
            .ivars()
            .window
            .makeFirstResponder(Some(&self.ivars().find_field));
        unsafe { self.ivars().find_field.selectText(None) };
    }

    pub fn hide_find_banner(&self) {
        if let Some(w) = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .window_mut(self.ivars().window_id)
        {
            w.find_bar_visible = false;
        }
        self.ivars()
            .find_status_label
            .setStringValue(&NSString::from_str(""));
        self.layout_subviews();
        self.focus_webview();
    }

    pub fn find_in_page(&self, backwards: bool) {
        let query = self.ivars().find_field.stringValue().to_string();
        if query.is_empty() {
            self.ivars()
                .find_status_label
                .setStringValue(&NSString::from_str(""));
            return;
        }
        let case_sensitive = self.ivars().find_case_btn.state() == NSControlStateValueOn;
        if let Some(tid) = self.active_tab_id() {
            let weak = self.retain_for_sink();
            if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
                host.find_text_with_options(&query, backwards, case_sensitive, move |found| {
                    let msg = if found { "Found" } else { "Not found" };
                    weak.ivars()
                        .find_status_label
                        .setStringValue(&NSString::from_str(msg));
                });
            }
        }
    }

    pub fn use_selection_for_find(&self) {
        let Some(tid) = self.active_tab_id() else { return };
        let weak = self.retain_for_sink();
        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
            host.eval_js_string("window.getSelection().toString()", move |sel_opt| {
                let text = sel_opt.unwrap_or_default();
                let clean = text.trim();
                if !clean.is_empty() {
                    weak.ivars()
                        .find_field
                        .setStringValue(&NSString::from_str(clean));
                }
                weak.show_find_banner();
                weak.find_in_page(false);
            });
        }
    }

    pub fn toggle_reader_mode(&self) {
        let Some(tid) = self.active_tab_id() else { return };
        let cur_url = {
            let st = self.ivars().shared.borrow();
            st.engine
                .window(self.ivars().window_id)
                .and_then(|w| w.active_tab())
                .map(|t| t.url.clone())
                .unwrap_or_default()
        };
        if cur_url.starts_with("app://reader") {
            let back = self
                .ivars()
                .reader_backup_urls
                .borrow_mut()
                .remove(&tid)
                .or_else(|| {
                    self.ivars()
                        .reader_articles
                        .borrow()
                        .get(&tid)
                        .map(|a| a.original_url.clone())
                })
                .unwrap_or_else(|| "app://start".to_string());
            self.navigate_active_tab(&back);
            return;
        }
        if cur_url.starts_with("app://") {
            self.set_transient_status("Reader Mode is only available for web articles.");
            return;
        }
        let weak = self.retain_for_sink();
        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
            host.eval_js_string(app_pages::READER_EXTRACT_JS, move |json_opt| {
                let Some(json) = json_opt else {
                    weak.set_transient_status("Reader Mode could not extract content from this page.");
                    return;
                };
                if let Some(article) = app_pages::parse_reader_json(&cur_url, &json) {
                    weak.ivars()
                        .reader_backup_urls
                        .borrow_mut()
                        .insert(tid, cur_url.clone());
                    weak.ivars()
                        .reader_articles
                        .borrow_mut()
                        .insert(tid, article);
                    if let Some(h) = weak.ivars().hosts.borrow().get(&tid) {
                        h.load_url("app://reader");
                    }
                } else {
                    weak.set_transient_status("No readable article found on this page.");
                }
            });
        }
    }

    fn reload_if_reader_active(&self) {
        if let Some(tid) = self.active_tab_id() {
            let is_reader = self
                .ivars()
                .shared
                .borrow()
                .engine
                .window(self.ivars().window_id)
                .and_then(|w| w.active_tab())
                .map(|t| t.url.starts_with("app://reader"))
                .unwrap_or(false);
            if is_reader {
                if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                    h.load_url("app://reader");
                }
            }
        }
    }

    pub fn show_reader_appearance_popover(&self) {
        let mtm = self.mtm();
        let prefs = self.ivars().shared.borrow().engine.prefs.clone();
        let view = self.ivars().info_vc.view();
        clear_subviews(&view);
        let w = 280.0;
        let h = 210.0;
        view.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w, h)));

        let hdr = NSTextField::labelWithString(&NSString::from_str("Reader Appearance"), mtm);
        hdr.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        hdr.setFrame(NSRect::new(NSPoint::new(14.0, h - 28.0), NSSize::new(200.0, 20.0)));
        view.addSubview(&hdr);

        let target_obj: &AnyObject = self.as_ref();
        let themes = [
            ("Light", ReaderTheme::Light),
            ("Sepia", ReaderTheme::Sepia),
            ("Gray", ReaderTheme::Gray),
            ("Dark", ReaderTheme::Dark),
        ];
        for (i, (lbl, t)) in themes.iter().enumerate() {
            let title = if prefs.reader_theme == *t {
                format!("● {lbl}")
            } else {
                lbl.to_string()
            };
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(&title),
                    Some(target_obj),
                    Some(sel!(onReaderThemeBtn:)),
                    mtm,
                )
            };
            b.setTag(i as isize);
            b.setFrame(NSRect::new(
                NSPoint::new(14.0 + i as f64 * 64.0, h - 70.0),
                NSSize::new(60.0, 28.0),
            ));
            view.addSubview(&b);
        }

        let fonts = ["Serif", "Sans", "Mono"];
        for (i, lbl) in fonts.iter().enumerate() {
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(lbl),
                    Some(target_obj),
                    Some(sel!(onReaderFontBtn:)),
                    mtm,
                )
            };
            b.setTag(i as isize);
            b.setFrame(NSRect::new(
                NSPoint::new(14.0 + i as f64 * 86.0, h - 112.0),
                NSSize::new(80.0, 26.0),
            ));
            view.addSubview(&b);
        }

        let sz_lbl = NSTextField::labelWithString(
            &NSString::from_str(&format!("Font Size: {}px", prefs.reader_font_size)),
            mtm,
        );
        sz_lbl.setFrame(NSRect::new(NSPoint::new(14.0, h - 152.0), NSSize::new(130.0, 20.0)));
        let sm = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("A−"),
                Some(target_obj),
                Some(sel!(onReaderSizeBtn:)),
                mtm,
            )
        };
        sm.setTag(-1);
        sm.setFrame(NSRect::new(NSPoint::new(152.0, h - 156.0), NSSize::new(50.0, 26.0)));
        let lg = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("A+"),
                Some(target_obj),
                Some(sel!(onReaderSizeBtn:)),
                mtm,
            )
        };
        lg.setTag(1);
        lg.setFrame(NSRect::new(NSPoint::new(210.0, h - 156.0), NSSize::new(50.0, 26.0)));
        view.addSubview(&sz_lbl);
        view.addSubview(&sm);
        view.addSubview(&lg);

        let exit_b = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Exit Reader Mode"),
                Some(target_obj),
                Some(sel!(onExitReaderBtn:)),
                mtm,
            )
        };
        exit_b.setFrame(NSRect::new(NSPoint::new(14.0, 14.0), NSSize::new(w - 28.0, 28.0)));
        view.addSubview(&exit_b);

        self.ivars().info_popover.setContentSize(NSSize::new(w, h));
        self.ivars()
            .info_popover
            .showRelativeToRect_ofView_preferredEdge(
                self.ivars().reader_btn.bounds(),
                &self.ivars().reader_btn,
                NSRectEdge::MinY,
            );
    }

    pub fn show_profile_popover(&self) {
        let mtm = self.mtm();
        let (profiles, cur_pid) = {
            let st = self.ivars().shared.borrow();
            let list = st
                .store
                .list_profiles()
                .unwrap_or_else(|_| vec![Profile::default_profile()]);
            let cur = st
                .engine
                .window(self.ivars().window_id)
                .map(|w| w.profile_id.clone())
                .unwrap_or_else(|| "default".to_string());
            (list, cur)
        };
        let view = self.ivars().info_vc.view();
        clear_subviews(&view);
        let w = 260.0;
        let h = (profiles.len().max(1) as f64 * 32.0 + 92.0).min(340.0);
        view.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w, h)));

        let hdr = NSTextField::labelWithString(&NSString::from_str("Profiles"), mtm);
        hdr.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        hdr.setFrame(NSRect::new(NSPoint::new(14.0, h - 28.0), NSSize::new(180.0, 20.0)));
        view.addSubview(&hdr);

        let target_obj: &AnyObject = self.as_ref();
        let mut ids = Vec::new();
        for (i, p) in profiles.iter().enumerate() {
            let y = h - 66.0 - i as f64 * 32.0;
            if y < 44.0 {
                break;
            }
            let title = if p.id == cur_pid {
                format!("✓  👤 {}", p.name)
            } else {
                format!("    👤 {}", p.name)
            };
            let btn = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(&title),
                    Some(target_obj),
                    Some(sel!(onSelectProfilePopover:)),
                    mtm,
                )
            };
            btn.setTag(ids.len() as isize);
            btn.setBordered(false);
            btn.setFrame(NSRect::new(NSPoint::new(12.0, y), NSSize::new(w - 24.0, 26.0)));
            ids.push(p.id.clone());
            view.addSubview(&btn);
        }
        *self.ivars().profile_pop_ids.borrow_mut() = ids;

        let mgr = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Manage Profiles…"),
                Some(target_obj),
                Some(sel!(onOpenProfilesManage:)),
                mtm,
            )
        };
        mgr.setFrame(NSRect::new(NSPoint::new(14.0, 12.0), NSSize::new(w - 28.0, 28.0)));
        view.addSubview(&mgr);

        self.ivars().info_popover.setContentSize(NSSize::new(w, h));
        self.ivars()
            .info_popover
            .showRelativeToRect_ofView_preferredEdge(
                self.ivars().profile_btn.bounds(),
                &self.ivars().profile_btn,
                NSRectEdge::MinY,
            );
    }

    pub fn switch_window_profile(&self, profile_id: &str) {
        let mtm = self.mtm();
        let (old_pid, is_private, active_tid, tabs_info) = {
            let mut st = self.ivars().shared.borrow_mut();
            let wid = self.ivars().window_id;
            let old = st
                .engine
                .window(wid)
                .map(|w| w.profile_id.clone())
                .unwrap_or_else(|| "default".to_string());
            let priv_flag = st.engine.window(wid).map(|w| w.is_private).unwrap_or(false);
            if old == profile_id || priv_flag {
                return;
            }
            if let Some(w) = st.engine.window_mut(wid) {
                w.profile_id = profile_id.to_string();
                for t in &mut w.tabs {
                    t.profile_id = profile_id.to_string();
                }
            }
            st.engine.prefs.active_profile_id = profile_id.to_string();
            let _ = st.store.save_preferences(&st.engine.prefs);
            let info: Vec<(TabId, String)> = st
                .engine
                .window(wid)
                .map(|w| w.tabs.iter().map(|t| (t.id, t.url.clone())).collect())
                .unwrap_or_default();
            let act = st.engine.window(wid).and_then(|w| w.active_tab_id);
            (old, priv_flag, act, info)
        };

        if old_pid != "default" {
            let old_ds = self
                .ivars()
                .shared
                .borrow()
                .profile_stores
                .store_for_profile(mtm, &old_pid, false);
            let shared_c = self.ivars().shared.clone();
            let old_pid_owned = old_pid.clone();
            export_data_store_cookies(&old_ds, move |cookies| {
                let st = shared_c.borrow();
                if let Some(ref crypto) = st.vault_crypto {
                    if let Ok(sealed) = crypto.seal_json(&cookies) {
                        let _ = st.store.save_profile_blob(
                            &old_pid_owned,
                            "cookies",
                            "jar",
                            &sealed,
                            now_ms() as i64,
                        );
                    }
                }
            });
        }

        let old_hosts: Vec<_> = self
            .ivars()
            .hosts
            .borrow_mut()
            .drain()
            .map(|(_, h)| h)
            .collect();
        for h in old_hosts {
            h.web_view.removeFromSuperview();
        }
        for (tid, url) in tabs_info {
            self.spawn_webview_for_tab(tid, is_private, &url);
        }
        if let Some(act) = active_tid {
            self.switch_visible_webview(act);
        }
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn set_window_user_agent(&self, ua: Option<&str>) {
        *self.ivars().custom_user_agent.borrow_mut() = ua.map(str::to_string);
        let hosts = self.ivars().hosts.borrow();
        for host in hosts.values() {
            host.set_custom_user_agent(ua);
        }
        drop(hosts);
        self.reload(false);
    }

    pub fn enable_and_notify_web_inspector(&self) {
        {
            let mut st = self.ivars().shared.borrow_mut();
            st.engine.prefs.developer_menu_enabled = true;
            let _ = st.store.save_preferences(&st.engine.prefs);
        }
        for host in self.ivars().hosts.borrow().values() {
            host.set_developer_extras(true);
        }
        self.set_transient_status("Web Inspector enabled: right-click any element and choose Inspect Element.");
    }

    pub fn apply_global_preferences_to_tabs(&self) {
        let (dev, min_font, js_global, userscripts) = {
            let st = self.ivars().shared.borrow();
            (
                st.engine.prefs.developer_menu_enabled,
                st.engine.prefs.minimum_font_size,
                st.engine.prefs.javascript_enabled,
                st.userscripts.clone(),
            )
        };
        for host in self.ivars().hosts.borrow().values() {
            host.set_developer_extras(dev);
            host.set_minimum_font_size(min_font);
            host.set_javascript_enabled(js_global);
            host.remove_all_user_scripts();
            inject_userscripts_to_host(host, &userscripts);
        }
        self.reapply_content_blockers_to_tabs();
        self.refresh_sidebar_and_favorites();
        self.refresh_chrome();
        self.layout_subviews();
    }

    pub fn set_automation_active(&self, active: bool) {
        if let Some(w) = self
            .ivars()
            .shared
            .borrow_mut()
            .engine
            .window_mut(self.ivars().window_id)
        {
            w.automation_active = active;
        }
        self.refresh_chrome();
        if active {
            self.set_transient_status("Agent Automation Active (local UNIX socket IPC)");
        } else {
            self.set_transient_status("Automation ended — user control restored.");
        }
    }

    pub fn navigate_tab(&self, tid: TabId, url: &str) {
        if !self.ivars().hosts.borrow().contains_key(&tid) {
            self.activate_tab(tid);
        }
        if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
            h.load_url(url);
        }
    }

    pub fn agent_eval_on_tab<F: Fn(Option<String>) + 'static>(
        &self,
        tid: Option<TabId>,
        script: &str,
        cb: F,
    ) -> bool {
        let Some(target_tid) = tid.or_else(|| self.active_tab_id()) else {
            return false;
        };
        if !self.ivars().hosts.borrow().contains_key(&target_tid) {
            self.activate_tab(target_tid);
        }
        if let Some(h) = self.ivars().hosts.borrow().get(&target_tid) {
            h.eval_js_string(script, cb);
            true
        } else {
            false
        }
    }

    pub fn capture_window_pngs<F: Fn(Option<(Vec<u8>, Option<Vec<u8>>, [f64; 4])>) + 'static>(
        &self,
        cb: F,
    ) {
        let root = &self.ivars().root_view;
        let bounds = root.bounds();
        let web_frame = self.ivars().web_container.frame();
        let top_offset = (bounds.size.height - (web_frame.origin.y + web_frame.size.height)).max(0.0);
        let rect_arr = [
            web_frame.origin.x,
            top_offset,
            web_frame.size.width,
            web_frame.size.height,
        ];
        let chrome_bytes = root
            .bitmapImageRepForCachingDisplayInRect(bounds)
            .and_then(|rep| {
                root.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
                let empty = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::new();
                unsafe {
                    rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &empty)
                }
                .map(|d| d.to_vec())
            });
        if let Some(tid) = self.active_tab_id() {
            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                h.take_snapshot(move |img_opt| {
                    let page_bytes = img_opt.and_then(|img| {
                        let tiff = img.TIFFRepresentation()?;
                        let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
                        let empty = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::new();
                        unsafe {
                            rep.representationUsingType_properties(
                                NSBitmapImageFileType::PNG,
                                &empty,
                            )
                        }
                        .map(|d| d.to_vec())
                    });
                    cb(chrome_bytes.clone().map(|c| (c, page_bytes, rect_arr)));
                });
                return;
            }
        }
        cb(chrome_bytes.map(|c| (c, None, rect_arr)));
    }

    pub fn go_back(&self) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                h.go_back();
            }
        }
    }

    pub fn go_forward(&self) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                h.go_forward();
            }
        }
    }

    pub fn reload(&self, from_origin: bool) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                if from_origin {
                    h.reload_from_origin();
                } else {
                    h.reload();
                }
            }
        }
    }

    pub fn stop_loading(&self) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                h.stop_loading();
            }
        }
    }

    pub fn adjust_zoom(&self, delta: f64) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                let next = (h.page_zoom() + delta).clamp(0.5, 3.0);
                h.set_page_zoom(next);
            }
        }
    }

    pub fn reset_zoom(&self) {
        if let Some(tid) = self.active_tab_id() {
            if let Some(h) = self.ivars().hosts.borrow().get(&tid) {
                h.set_page_zoom(1.0);
            }
        }
    }

    fn update_omnibox_popover(&self) {
        let query = self.ivars().address_field.stringValue().to_string();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            unsafe { self.ivars().omnibox_popover.performClose(None) };
            return;
        }
        let mtm = self.mtm();
        let suggestions = {
            let st = self.ivars().shared.borrow();
            let mut items = st.store.search_omnibox(trimmed, 7).unwrap_or_default();
            let tpl = &st.engine.prefs.default_search_engine_template;
            let search_url = normalize_user_input_to_url(trimmed, tpl);
            items.push(browser_storage::OmniboxSuggestion {
                kind: SuggestionKind::Search,
                title: format!("Search for “{trimmed}”"),
                url: search_url,
                score: 0,
            });
            items
        };

        let pop_view = self.ivars().omnibox_vc.view();
        clear_subviews(&pop_view);
        let mut urls = Vec::new();
        let target_obj: &AnyObject = self.as_ref();
        let row_h = 28.0;
        let pop_w = self.ivars().address_capsule.frame().size.width.max(420.0);
        let total_h = (suggestions.len() as f64 * row_h + 12.0).max(40.0);
        pop_view.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(pop_w, total_h)));

        for (i, item) in suggestions.iter().enumerate() {
            let y = total_h - 6.0 - (i as f64 + 1.0) * row_h;
            let sym = match item.kind {
                SuggestionKind::Bookmark => "star.fill",
                SuggestionKind::History => "clock",
                SuggestionKind::Search => "magnifyingglass",
            };
            let label = format!("  {} — {}", item.title, display_host_for_url(&item.url));
            let btn = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(&label),
                    Some(target_obj),
                    Some(sel!(onSuggestionClicked:)),
                    mtm,
                )
            };
            btn.setTag(i as isize);
            btn.setBordered(false);
            btn.setAlignment(NSTextAlignment::Left);
            btn.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                btn.setImage(Some(&img));
                btn.setImagePosition(NSCellImagePosition::ImageLeft);
                btn.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            }
            btn.setFont(Some(&NSFont::systemFontOfSize(12.5)));
            btn.setFrame(NSRect::new(
                NSPoint::new(8.0, y),
                NSSize::new(pop_w - 16.0, row_h - 2.0),
            ));
            pop_view.addSubview(&btn);
            urls.push(item.url.clone());
        }
        *self.ivars().omnibox_urls.borrow_mut() = urls;
        self.ivars().omnibox_popover.setContentSize(NSSize::new(pop_w, total_h));
        if !self.ivars().omnibox_popover.isShown() {
            self.ivars().omnibox_popover.showRelativeToRect_ofView_preferredEdge(
                self.ivars().address_capsule.bounds(),
                &self.ivars().address_capsule,
                NSRectEdge::MinY,
            );
        }
    }

    fn rebuild_favorites_bar(&self) {
        let mtm = self.mtm();
        let stack = &self.ivars().favorites_stack;
        clear_arranged_subviews(stack);
        let items = self
            .ivars()
            .shared
            .borrow()
            .store
            .list_bookmarks(Some("Favorites"))
            .unwrap_or_default();
        let target_obj: &AnyObject = self.as_ref();
        for b in items.into_iter().take(12) {
            let btn = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(&b.title),
                    Some(target_obj),
                    Some(sel!(onFavoriteUrlClicked:)),
                    mtm,
                )
            };
            btn.setBordered(false);
            btn.setFont(Some(&NSFont::systemFontOfSize(11.5)));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("globe"),
                None,
            ) {
                btn.setImage(Some(&img));
                btn.setImagePosition(NSCellImagePosition::ImageLeft);
                let col = NSColor::labelColor().colorWithAlphaComponent(0.78);
                btn.setContentTintColor(Some(&col));
            }
            btn.setToolTip(Some(&NSString::from_str(&b.url)));
            stack.addArrangedSubview(&btn);
        }
    }

    fn rebuild_sidebar_list(&self) {
        let mtm = self.mtm();
        let (section, visible) = {
            let st = self.ivars().shared.borrow();
            let w = st.engine.window(self.ivars().window_id);
            (
                w.map(|x| x.sidebar_section).unwrap_or(SidebarSection::Bookmarks),
                w.map(|x| x.sidebar_visible).unwrap_or(false),
            )
        };
        let seg_idx = match section {
            SidebarSection::ReadingList => 1,
            SidebarSection::History | SidebarSection::TabGroups => 2,
            SidebarSection::Bookmarks => 0,
        };
        self.ivars().sidebar_seg.setSelectedSegment(seg_idx);
        self.ivars().sidebar_add_btn.setTitle(&NSString::from_str(
            if section == SidebarSection::ReadingList {
                "Add to Reading List"
            } else {
                "Add Bookmark"
            },
        ));
        if !visible {
            return;
        }
        let list = &self.ivars().sidebar_list;
        clear_subviews(list);
        let scroll_bounds = self.ivars().sidebar_scroll.bounds();
        let avail_w = scroll_bounds.size.width.max(SIDEBAR_W);
        let row_h = 32.0;

        let mut rows: Vec<(&'static str, String, SidebarTarget, Option<SidebarTarget>)> = Vec::new();
        {
            let st = self.ivars().shared.borrow();
            match section {
                SidebarSection::Bookmarks => {
                    for b in st.store.list_bookmarks(None).unwrap_or_default() {
                        rows.push((
                            "book",
                            format!(" {}  —  {}", b.title, display_host_for_url(&b.url)),
                            SidebarTarget::Url(b.url.clone()),
                            Some(SidebarTarget::DeleteBookmark(b.url)),
                        ));
                    }
                }
                SidebarSection::ReadingList => {
                    for r in st.store.list_reading_list().unwrap_or_default() {
                        let tag = if r.archive_path.is_some() { "Offline" } else { "Online" };
                        rows.push((
                            "eyeglasses",
                            format!(" {}  ·  {}", r.title, tag),
                            SidebarTarget::ReadingItem {
                                id: r.id,
                                fallback_url: r.url,
                            },
                            Some(SidebarTarget::DeleteReading(r.id)),
                        ));
                    }
                }
                SidebarSection::History | SidebarSection::TabGroups => {
                    for h in st.store.list_history(80).unwrap_or_default() {
                        rows.push((
                            "clock",
                            format!(" {}  ·  {}", h.title, h.host),
                            SidebarTarget::Url(h.url),
                            None,
                        ));
                    }
                }
            }
        }

        let total_h = (rows.len() as f64 * row_h + 12.0).max(scroll_bounds.size.height);
        list.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(avail_w, total_h)));
        let target_obj: &AnyObject = self.as_ref();
        let mut actions = Vec::new();

        for (i, (icon_name, label, open_target, del_target)) in rows.into_iter().enumerate() {
            let y = total_h - 6.0 - (i as f64 + 1.0) * row_h;
            let open_tag = actions.len();
            actions.push(open_target);

            let open_btn = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(&label),
                    Some(target_obj),
                    Some(sel!(onSidebarItemClicked:)),
                    mtm,
                )
            };
            open_btn.setTag(open_tag as isize);
            open_btn.setBordered(false);
            open_btn.setFont(Some(&NSFont::systemFontOfSize(12.0)));
            open_btn.setAlignment(NSTextAlignment::Left);
            open_btn.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(icon_name),
                None,
            ) {
                open_btn.setImage(Some(&img));
                open_btn.setImagePosition(NSCellImagePosition::ImageLeft);
                open_btn.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            }
            let btn_w = if del_target.is_some() { avail_w - 34.0 } else { avail_w - 14.0 };
            open_btn.setFrame(NSRect::new(
                NSPoint::new(8.0, y),
                NSSize::new(btn_w.max(80.0), row_h - 4.0),
            ));
            list.addSubview(&open_btn);

            if let Some(dt) = del_target {
                let del_tag = actions.len();
                actions.push(dt);
                let del_btn = make_symbol_button(mtm, "xmark", "Remove");
                unsafe {
                    del_btn.setTarget(Some(target_obj));
                    del_btn.setAction(Some(sel!(onSidebarItemClicked:)));
                }
                del_btn.setTag(del_tag as isize);
                del_btn.setFrame(NSRect::new(
                    NSPoint::new(avail_w - 26.0, y + 5.0),
                    NSSize::new(18.0, 18.0),
                ));
                list.addSubview(&del_btn);
            }
        }
        *self.ivars().sidebar_urls.borrow_mut() = actions;
    }

    fn capture_all_open_snapshots(&self) {
        let host_ids: Vec<TabId> = self.ivars().hosts.borrow().keys().copied().collect();
        let hosts = self.ivars().hosts.borrow();
        for tid in host_ids {
            if let Some(host) = hosts.get(&tid) {
                let weak = self.retain_for_sink();
                host.take_snapshot(move |img_opt| {
                    if let Some(img) = img_opt {
                        weak.ivars().snapshots.borrow_mut().insert(tid, img);
                        if weak.is_overview_visible() {
                            weak.rebuild_overview_cards();
                        }
                    }
                });
            }
        }
    }

    fn rebuild_overview_cards(&self) {
        let mtm = self.mtm();
        let grid = &self.ivars().overview_grid;
        clear_subviews(grid);
        let scroll_bounds = self.ivars().overview_scroll.bounds();
        let avail_w = scroll_bounds.size.width.max(400.0);
        let cols = ((avail_w / 260.0).floor() as usize).clamp(2, 4);
        let gap = 18.0;
        let card_w = ((avail_w - gap * (cols as f64 + 1.0)) / cols as f64).max(180.0);
        let card_h = card_w * 0.68 + 38.0;

        let tabs = {
            let st = self.ivars().shared.borrow();
            st.engine
                .window(self.ivars().window_id)
                .map(|w| (w.tabs.clone(), w.active_tab_id))
        };
        let Some((tabs, active_id)) = tabs else { return };
        let rows = (tabs.len() + cols - 1) / cols;
        let total_h = (rows as f64 * (card_h + gap) + gap).max(scroll_bounds.size.height);
        grid.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(avail_w, total_h)));

        let target_obj: &AnyObject = self.as_ref();
        let snaps = self.ivars().snapshots.borrow();

        for (i, tab) in tabs.iter().enumerate() {
            let col = i % cols;
            let row = i / cols;
            let x = gap + col as f64 * (card_w + gap);
            let y = total_h - gap - (row as f64 + 1.0) * (card_h + gap) + gap;

            let card = NSView::initWithFrame(
                NSView::alloc(mtm),
                NSRect::new(NSPoint::new(x, y), NSSize::new(card_w, card_h)),
            );
            card.setWantsLayer(true);
            if let Some(layer) = card.layer() {
                let bg = NSColor::windowBackgroundColor().colorWithAlphaComponent(0.92);
                layer.setBackgroundColor(Some(&bg.CGColor()));
                layer.setCornerRadius(10.0);
                if Some(tab.id) == active_id {
                    layer.setBorderWidth(2.0);
                    layer.setBorderColor(Some(&NSColor::controlAccentColor().CGColor()));
                }
            }

            let title_lbl = NSTextField::labelWithString(&NSString::from_str(&tab.title), mtm);
            title_lbl.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
            title_lbl.setFrame(NSRect::new(
                NSPoint::new(10.0, card_h - 26.0),
                NSSize::new(card_w - 40.0, 18.0),
            ));

            let close_btn = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str("✕"),
                    Some(target_obj),
                    Some(sel!(onTabCloseClicked:)),
                    mtm,
                )
            };
            close_btn.setTag(tab.id as isize);
            close_btn.setBordered(false);
            close_btn.setFrame(NSRect::new(
                NSPoint::new(card_w - 28.0, card_h - 26.0),
                NSSize::new(20.0, 20.0),
            ));

            let thumb = NSImageView::initWithFrame(
                NSImageView::alloc(mtm),
                NSRect::new(NSPoint::new(8.0, 8.0), NSSize::new(card_w - 16.0, card_h - 40.0)),
            );
            thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            if let Some(img) = snaps.get(&tab.id) {
                thumb.setImage(Some(img));
            }

            let click_overlay = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(""),
                    Some(target_obj),
                    Some(sel!(onTabClicked:)),
                    mtm,
                )
            };
            click_overlay.setTag(tab.id as isize);
            click_overlay.setBordered(false);
            click_overlay.setTransparent(true);
            click_overlay.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(card_w, card_h - 28.0),
            ));

            card.addSubview(&thumb);
            card.addSubview(&title_lbl);
            card.addSubview(&click_overlay);
            card.addSubview(&close_btn);
            grid.addSubview(&card);
        }
    }

    fn switch_visible_webview(&self, tid: TabId) {
        let container = &self.ivars().web_container;
        clear_subviews(container);
        if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
            host.web_view.setFrame(container.bounds());
            container.addSubview(&host.web_view);
        }
    }

    fn refresh_chrome(&self) {
        let mtm = self.mtm();
        let st = self.ivars().shared.borrow();
        let Some(win) = st.engine.window(self.ivars().window_id) else {
            return;
        };

        let is_compact = st.engine.prefs.tab_layout == TabLayoutMode::Compact;

        let active_profile_name = st
            .engine
            .profiles
            .iter()
            .find(|p| p.id == win.profile_id)
            .map(|p| p.name.as_str())
            .unwrap_or("Personal");
        let prof_label = if win.is_private {
            " Private".to_string()
        } else if win.profile_id != "default" {
            format!(" {active_profile_name}")
        } else {
            String::new()
        };
        self.ivars()
            .profile_btn
            .setTitle(&NSString::from_str(&prof_label));

        if let Some(active) = win.active_tab() {
            let shown = if active.url == "app://start" {
                String::new()
            } else if st.engine.prefs.show_full_url {
                active.url.clone()
            } else {
                display_host_for_url(&active.url)
            };
            self.ivars()
                .address_field
                .setStringValue(&NSString::from_str(&shown));
            self.ivars().back_btn.setEnabled(active.can_go_back);
            self.ivars().forward_btn.setEnabled(active.can_go_forward);

            let icon_name = if active.is_loading { "xmark" } else { "arrow.clockwise" };
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(icon_name),
                None,
            ) {
                self.ivars().reload_btn.setImage(Some(&img));
            }
            let title_str = if win.automation_active {
                format!("{} — [Automated]", active.title)
            } else {
                active.title.clone()
            };
            self.ivars()
                .window
                .setTitle(&NSString::from_str(&title_str));

            let shield_tint = if active.url.starts_with("https://") {
                NSColor::systemGreenColor()
            } else {
                NSColor::secondaryLabelColor()
            };
            self.ivars().shield_btn.setContentTintColor(Some(&shield_tint));
            let reader_tint = if active.is_reader_active {
                NSColor::controlAccentColor()
            } else {
                NSColor::secondaryLabelColor()
            };
            self.ivars().reader_btn.setContentTintColor(Some(&reader_tint));

            if let Some(layer) = self.ivars().toolbar_bar.layer() {
                let bg = if win.automation_active {
                    Some(NSColor::systemOrangeColor().colorWithAlphaComponent(0.24))
                } else if win.is_private {
                    Some(NSColor::colorWithSRGBRed_green_blue_alpha(0.13, 0.13, 0.16, 0.92))
                } else if is_compact && st.engine.prefs.show_color_in_compact_tab_bar {
                    active
                        .theme_color_hex
                        .as_deref()
                        .and_then(|hex| hex_to_nscolor(hex, 0.82))
                } else {
                    None
                };
                layer.setBackgroundColor(bg.as_ref().map(|c| c.CGColor()).as_deref());
            }
        }

        clear_subviews(&self.ivars().tab_container);
        clear_arranged_subviews(&self.ivars().compact_tab_strip);

        let target_obj: &AnyObject = self.as_ref();
        let total_w = self.ivars().root_view.bounds().size.width.max(560.0);
        let pinned_cnt = win.tabs.iter().filter(|t| t.is_pinned).count();
        let unpinned_cnt = win.tabs.len().saturating_sub(pinned_cnt).max(1);
        let pinned_w = 40.0;
        let avail_unpinned = (total_w - (pinned_cnt as f64 * pinned_w)).max(120.0);
        let unpinned_w = (avail_unpinned / unpinned_cnt as f64).max(88.0);

        let mut x_cursor = 0.0;
        for tab in &win.tabs {
            let is_active = win.active_tab_id == Some(tab.id);
            if is_compact {
                if !is_active {
                    let pill = make_tab_pill(
                        mtm,
                        target_obj,
                        tab.id,
                        &tab.title,
                        tab.is_pinned,
                        tab.has_audio,
                        tab.is_muted,
                        tab.is_hibernated,
                        false,
                        true,
                        136.0,
                    );
                    self.ivars().compact_tab_strip.addArrangedSubview(&pill);
                }
            } else {
                let tw = if tab.is_pinned { pinned_w } else { unpinned_w };
                let pill = make_tab_pill(
                    mtm,
                    target_obj,
                    tab.id,
                    &tab.title,
                    tab.is_pinned,
                    tab.has_audio,
                    tab.is_muted,
                    tab.is_hibernated,
                    is_active,
                    false,
                    tw,
                );
                pill.setFrame(NSRect::new(
                    NSPoint::new(x_cursor, 0.0),
                    NSSize::new(tw, TABSTRIP_H),
                ));
                self.ivars().tab_container.addSubview(&pill);
                x_cursor += tw;
            }
        }

        self.ivars()
            .status_label
            .setStringValue(&NSString::from_str(if st.engine.prefs.show_status_bar {
                win.active_tab().map(|t| t.url.as_str()).unwrap_or("")
            } else {
                ""
            }));
    }

    fn layout_subviews(&self) {
        let bounds = self.ivars().root_view.bounds();
        let w = bounds.size.width;
        let h = bounds.size.height;

        let (layout_mode, win_tabs, show_favs, show_find, show_status, sidebar_vis, overview_vis, custom_prof) = {
            let st = self.ivars().shared.borrow();
            let win = st.engine.window(self.ivars().window_id);
            let pid = win.map(|x| x.profile_id.as_str()).unwrap_or("default");
            let is_priv = win.map(|x| x.is_private).unwrap_or(false);
            (
                st.engine.prefs.tab_layout,
                win.map(|x| x.tabs.len()).unwrap_or(1),
                st.engine.prefs.show_favorites_bar,
                win.map(|x| x.find_bar_visible).unwrap_or(false),
                st.engine.prefs.show_status_bar,
                win.map(|x| x.sidebar_visible).unwrap_or(false),
                win.map(|x| x.overview_visible).unwrap_or(false),
                is_priv || pid != "default",
            )
        };

        let show_separate_strip = layout_mode == TabLayoutMode::Separate && win_tabs > 1;
        let is_compact = layout_mode == TabLayoutMode::Compact;

        let strip_h = if show_separate_strip { TABSTRIP_H } else { 0.0 };
        let fav_h = if show_favs { FAVBAR_H } else { 0.0 };
        let find_h = if show_find { FINDBAR_H } else { 0.0 };
        let status_h = if show_status { STATUSBAR_H } else { 0.0 };
        let sidebar_w = if sidebar_vis { SIDEBAR_W } else { 0.0 };

        let toolbar_y = (h - TOOLBAR_H).max(0.0);
        self.ivars().toolbar_bar.setFrame(NSRect::new(
            NSPoint::new(0.0, toolbar_y),
            NSSize::new(w, TOOLBAR_H),
        ));
        self.ivars().toolbar_sep.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(w, 1.0),
        ));

        let btn_y = 11.0;
        let left_x = 78.0;
        self.ivars().sidebar_btn.setFrame(NSRect::new(
            NSPoint::new(left_x, btn_y),
            NSSize::new(30.0, 30.0),
        ));
        self.ivars().sidebar_divider.setFrame(NSRect::new(
            NSPoint::new(left_x + 36.0, 16.0),
            NSSize::new(1.0, 20.0),
        ));
        self.ivars().back_btn.setFrame(NSRect::new(
            NSPoint::new(left_x + 42.0, btn_y),
            NSSize::new(28.0, 30.0),
        ));
        self.ivars().forward_btn.setFrame(NSRect::new(
            NSPoint::new(left_x + 70.0, btn_y),
            NSSize::new(28.0, 30.0),
        ));
        let profile_x = left_x + 102.0;
        let profile_w = if custom_prof { 92.0 } else { 30.0 };
        self.ivars().profile_btn.setFrame(NSRect::new(
            NSPoint::new(profile_x, btn_y),
            NSSize::new(profile_w, 30.0),
        ));

        let right_margin = 14.0;
        let overview_x = (w - right_margin - 28.0).max(profile_x + profile_w + 260.0);
        let new_tab_x = (overview_x - 32.0).max(profile_x + profile_w + 228.0);
        let downloads_x = (new_tab_x - 32.0).max(profile_x + profile_w + 196.0);
        let layout_x = (downloads_x - 32.0).max(profile_x + profile_w + 164.0);

        self.ivars().overview_btn.setFrame(NSRect::new(
            NSPoint::new(overview_x, btn_y),
            NSSize::new(28.0, 30.0),
        ));
        self.ivars().new_tab_btn.setFrame(NSRect::new(
            NSPoint::new(new_tab_x, btn_y),
            NSSize::new(28.0, 30.0),
        ));
        self.ivars().downloads_btn.setFrame(NSRect::new(
            NSPoint::new(downloads_x, btn_y),
            NSSize::new(28.0, 30.0),
        ));
        self.ivars().layout_btn.setFrame(NSRect::new(
            NSPoint::new(layout_x, btn_y),
            NSSize::new(28.0, 30.0),
        ));

        let mid_start = profile_x + profile_w + 10.0;
        let mid_end = layout_x - 10.0;
        let mid_w = (mid_end - mid_start).max(200.0);
        let cap_h = 30.0;
        let cap_y = (TOOLBAR_H - cap_h) * 0.5;

        let cap_rect = if is_compact {
            let inactive_count = win_tabs.saturating_sub(1);
            let strip_w = if inactive_count > 0 {
                (inactive_count as f64 * 140.0).min(mid_w * 0.48)
            } else {
                0.0
            };
            self.ivars().compact_tab_strip.setHidden(inactive_count == 0);
            self.ivars().compact_tab_strip.setFrame(NSRect::new(
                NSPoint::new(mid_start, cap_y + 1.0),
                NSSize::new(strip_w, 28.0),
            ));
            let cap_x = mid_start + strip_w + if strip_w > 0.0 { 8.0 } else { 0.0 };
            let cap_w = (mid_end - cap_x).max(200.0);
            NSRect::new(NSPoint::new(cap_x, cap_y), NSSize::new(cap_w, cap_h))
        } else {
            self.ivars().compact_tab_strip.setHidden(true);
            let cap_w = mid_w.min(620.0);
            let cap_x = mid_start + (mid_w - cap_w) * 0.5;
            NSRect::new(NSPoint::new(cap_x, cap_y), NSSize::new(cap_w, cap_h))
        };

        self.ivars().address_capsule.setFrame(cap_rect);
        let cw = cap_rect.size.width;
        self.ivars().shield_btn.setFrame(NSRect::new(
            NSPoint::new(6.0, 3.0),
            NSSize::new(24.0, 24.0),
        ));
        self.ivars().reader_btn.setFrame(NSRect::new(
            NSPoint::new(32.0, 3.0),
            NSSize::new(24.0, 24.0),
        ));
        self.ivars().reload_btn.setFrame(NSRect::new(
            NSPoint::new((cw - 30.0).max(60.0), 3.0),
            NSSize::new(24.0, 24.0),
        ));
        self.ivars().address_field.setFrame(NSRect::new(
            NSPoint::new(60.0, 5.0),
            NSSize::new((cw - 94.0).max(80.0), 20.0),
        ));

        let strip_y = (toolbar_y - strip_h).max(0.0);
        if show_separate_strip {
            self.ivars().tab_strip_bar.setHidden(false);
            self.ivars().tab_strip_bar.setFrame(NSRect::new(
                NSPoint::new(0.0, strip_y),
                NSSize::new(w, strip_h),
            ));
            self.ivars().tab_container.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w, strip_h),
            ));
            self.ivars().tab_sep.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w, 1.0),
            ));
        } else {
            self.ivars().tab_strip_bar.setHidden(true);
        }

        let fav_y = (strip_y - fav_h).max(0.0);
        self.ivars().favorites_bar.setHidden(!show_favs);
        if show_favs {
            self.ivars().favorites_bar.setFrame(NSRect::new(
                NSPoint::new(0.0, fav_y),
                NSSize::new(w, fav_h),
            ));
            self.ivars().favorites_stack.setFrame(NSRect::new(
                NSPoint::new(16.0, 2.0),
                NSSize::new((w - 32.0).max(0.0), fav_h - 4.0),
            ));
            self.ivars().favorites_sep.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w, 1.0),
            ));
        }

        let find_y = (fav_y - find_h).max(0.0);
        self.ivars().find_bar.setHidden(!show_find);
        if show_find {
            self.ivars().find_bar.setFrame(NSRect::new(
                NSPoint::new(0.0, find_y),
                NSSize::new(w, find_h),
            ));
            let fx = (w - 490.0).max(12.0);
            self.ivars().find_status_label.setFrame(NSRect::new(
                NSPoint::new((fx - 96.0).max(8.0), 7.0),
                NSSize::new(88.0, 18.0),
            ));
            self.ivars().find_field.setFrame(NSRect::new(
                NSPoint::new(fx, 5.0),
                NSSize::new(220.0, 24.0),
            ));
            self.ivars().find_prev_btn.setFrame(NSRect::new(
                NSPoint::new(fx + 226.0, 5.0),
                NSSize::new(28.0, 24.0),
            ));
            self.ivars().find_next_btn.setFrame(NSRect::new(
                NSPoint::new(fx + 258.0, 5.0),
                NSSize::new(28.0, 24.0),
            ));
            self.ivars().find_case_btn.setFrame(NSRect::new(
                NSPoint::new(fx + 294.0, 6.0),
                NSSize::new(104.0, 22.0),
            ));
            self.ivars().find_done_btn.setFrame(NSRect::new(
                NSPoint::new(fx + 404.0, 5.0),
                NSSize::new(66.0, 24.0),
            ));
        }

        self.ivars().status_label.setHidden(!show_status);
        if show_status {
            self.ivars().status_label.setFrame(NSRect::new(
                NSPoint::new(10.0, 2.0),
                NSSize::new((w - 20.0).max(0.0), status_h - 4.0),
            ));
        }

        let web_y = status_h;
        let web_h = (h - TOOLBAR_H - strip_h - fav_h - find_h - status_h).max(0.0);

        self.ivars().sidebar_view.setHidden(!sidebar_vis);
        if sidebar_vis {
            self.ivars().sidebar_view.setFrame(NSRect::new(
                NSPoint::new(0.0, web_y),
                NSSize::new(sidebar_w, web_h),
            ));
            let top_y = (web_h - 36.0).max(0.0);
            self.ivars().sidebar_seg.setFrame(NSRect::new(
                NSPoint::new(10.0, top_y),
                NSSize::new(sidebar_w - 20.0, 26.0),
            ));
            let add_y = (top_y - 30.0).max(0.0);
            self.ivars().sidebar_add_btn.setFrame(NSRect::new(
                NSPoint::new(10.0, add_y),
                NSSize::new(sidebar_w - 20.0, 22.0),
            ));
            self.ivars().sidebar_scroll.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(sidebar_w - 1.0, add_y),
            ));
            self.ivars().sidebar_sep.setFrame(NSRect::new(
                NSPoint::new(sidebar_w - 1.0, 0.0),
                NSSize::new(1.0, web_h),
            ));
        }

        let content_rect = NSRect::new(
            NSPoint::new(sidebar_w, web_y),
            NSSize::new((w - sidebar_w).max(0.0), web_h),
        );
        self.ivars().web_container.setFrame(content_rect);
        self.ivars().overview_backdrop.setHidden(!overview_vis);
        self.ivars().overview_backdrop.setFrame(content_rect);
        self.ivars()
            .overview_scroll
            .setFrame(self.ivars().overview_backdrop.bounds());

        if let Some(tid) = self.active_tab_id() {
            if let Some(host) = self.ivars().hosts.borrow().get(&tid) {
                host.web_view.setFrame(self.ivars().web_container.bounds());
            }
        }
    }
}

fn make_transient_popover(
    mtm: MainThreadMarker,
    width: f64,
    height: f64,
) -> (Retained<NSPopover>, Retained<NSViewController>) {
    let vc = NSViewController::initWithNibName_bundle(NSViewController::alloc(mtm), None, None);
    let view = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::ZERO, NSSize::new(width, height)),
    );
    vc.setView(&view);
    let popover = NSPopover::init(NSPopover::alloc(mtm));
    popover.setBehavior(NSPopoverBehavior::Transient);
    popover.setContentViewController(Some(&vc));
    (popover, vc)
}

pub(crate) fn clear_subviews(view: &NSView) {
    let subs: Vec<Retained<NSView>> = view.subviews().to_vec();
    for v in subs {
        v.removeFromSuperview();
    }
}

fn clear_arranged_subviews(stack: &NSStackView) {
    let subs: Vec<Retained<NSView>> = stack.arrangedSubviews().to_vec();
    for v in subs {
        stack.removeArrangedSubview(&v);
        v.removeFromSuperview();
    }
}

fn make_hairline_separator(mtm: MainThreadMarker) -> Retained<NSView> {
    let sep = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
    sep.setWantsLayer(true);
    if let Some(layer) = sep.layer() {
        let col = NSColor::separatorColor().colorWithAlphaComponent(0.5);
        layer.setBackgroundColor(Some(&col.CGColor()));
    }
    sep
}

fn make_symbol_button(mtm: MainThreadMarker, symbol: &str, tooltip: &str) -> Retained<NSButton> {
    let img =
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), None);
    let btn = match img {
        Some(i) => unsafe { NSButton::buttonWithImage_target_action(&i, None, None, mtm) },
        None => unsafe {
            NSButton::buttonWithTitle_target_action(&NSString::from_str(tooltip), None, None, mtm)
        },
    };
    btn.setBordered(false);
    btn.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    btn.setToolTip(Some(&NSString::from_str(tooltip)));
    btn
}

fn make_text_button(mtm: MainThreadMarker, title: &str) -> Retained<NSButton> {
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(&NSString::from_str(title), None, None, mtm)
    };
    btn.setBordered(false);
    btn.setFont(Some(&NSFont::systemFontOfSize(11.5)));
    btn
}

#[allow(clippy::too_many_arguments)]
fn make_tab_pill(
    mtm: MainThreadMarker,
    target: &AnyObject,
    tab_id: TabId,
    title: &str,
    pinned: bool,
    has_audio: bool,
    muted: bool,
    hibernated: bool,
    active: bool,
    compact_mode: bool,
    width: f64,
) -> Retained<NSView> {
    let h = if compact_mode { 28.0 } else { TABSTRIP_H };
    let container = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::ZERO, NSSize::new(width, h)),
    );
    container.setWantsLayer(true);
    if let Some(layer) = container.layer() {
        let color = if active {
            if compact_mode {
                NSColor::controlBackgroundColor().colorWithAlphaComponent(0.95)
            } else {
                NSColor::selectedContentBackgroundColor()
                    .colorWithAlphaComponent(0.0)
            }
        } else if compact_mode {
            NSColor::quaternaryLabelColor().colorWithAlphaComponent(0.16)
        } else {
            NSColor::blackColor().colorWithAlphaComponent(0.16)
        };
        let active_tint = if active && !compact_mode {
            NSColor::windowBackgroundColor().colorWithAlphaComponent(0.55)
        } else {
            color
        };
        layer.setBackgroundColor(Some(&active_tint.CGColor()));
        if compact_mode {
            layer.setCornerRadius(6.0);
        } else if active {
            layer.setCornerRadius(0.0);
        }
    }

    if !active && !compact_mode {
        let div = make_hairline_separator(mtm);
        div.setFrame(NSRect::new(NSPoint::new(width - 1.0, 5.0), NSSize::new(1.0, h - 10.0)));
        container.addSubview(&div);
        let top_sep = make_hairline_separator(mtm);
        top_sep.setFrame(NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(width, 1.0)));
        container.addSubview(&top_sep);
    }

    if pinned {
        let btn = if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("pin.fill"),
            None,
        ) {
            let b = unsafe { NSButton::buttonWithImage_target_action(&img, Some(target), Some(sel!(onTabClicked:)), mtm) };
            b.setBordered(false);
            let tint = if active {
                NSColor::controlAccentColor()
            } else {
                NSColor::secondaryLabelColor()
            };
            b.setContentTintColor(Some(&tint));
            b
        } else {
            unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str("•"),
                    Some(target),
                    Some(sel!(onTabClicked:)),
                    mtm,
                )
            }
        };
        btn.setTag(tab_id as isize);
        btn.setToolTip(Some(&NSString::from_str(title)));
        btn.setFrame(NSRect::new(NSPoint::new(4.0, 4.0), NSSize::new((width - 8.0).max(20.0), h - 8.0)));
        container.addSubview(&btn);
        return container;
    }

    // Safari places close X on the left edge of each tab
    let close_btn = make_symbol_button(mtm, "xmark", "Close Tab (Cmd-W)");
    unsafe {
        close_btn.setTarget(Some(target));
        close_btn.setAction(Some(sel!(onTabCloseClicked:)));
    }
    close_btn.setTag(tab_id as isize);
    close_btn.setFrame(NSRect::new(NSPoint::new(6.0, (h - 16.0) * 0.5), NSSize::new(16.0, 16.0)));
    container.addSubview(&close_btn);

    let show_audio_or_sleep = has_audio || muted || hibernated;
    let right_pad = if show_audio_or_sleep { 28.0 } else { 8.0 };

    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(sel!(onTabClicked:)),
            mtm,
        )
    };
    btn.setTag(tab_id as isize);
    btn.setBordered(false);
    let font = if active {
        NSFont::systemFontOfSize_weight(11.5, 0.25)
    } else {
        NSFont::systemFontOfSize(11.5)
    };
    btn.setFont(Some(&font));
    btn.setAlignment(NSTextAlignment::Center);
    btn.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let label_tint = if active {
        NSColor::labelColor()
    } else {
        NSColor::secondaryLabelColor()
    };
    btn.setContentTintColor(Some(&label_tint));
    btn.setFrame(NSRect::new(
        NSPoint::new(24.0, 3.0),
        NSSize::new((width - 24.0 - right_pad).max(36.0), h - 6.0),
    ));
    container.addSubview(&btn);

    if show_audio_or_sleep {
        let sym = if muted {
            "speaker.slash.fill"
        } else if has_audio {
            "speaker.wave.2.fill"
        } else {
            "moon.zzz.fill"
        };
        let status_btn = make_symbol_button(mtm, sym, if muted { "Unmute Tab" } else { "Mute Tab" });
        unsafe {
            status_btn.setTarget(Some(target));
            status_btn.setAction(Some(sel!(onTabMuteClicked:)));
        }
        status_btn.setTag(tab_id as isize);
        status_btn.setFrame(NSRect::new(
            NSPoint::new(width - 24.0, (h - 16.0) * 0.5),
            NSSize::new(18.0, 16.0),
        ));
        container.addSubview(&status_btn);
    }

    container
}

fn inject_userscripts_to_host(host: &WebViewTabHost, scripts: &[UserScriptEntry]) {
    for s in scripts {
        if !s.enabled {
            continue;
        }
        let pats_json = serde_json::to_string(&s.match_patterns).unwrap_or_else(|_| "[]".into());
        let wrapped = format!(
            "(function(){{try{{const pats={};const u=location.href;const ok=pats.some(p=>{{if(p==='*://*/*'||p==='<all_urls>')return u.startsWith('http');if(p.startsWith('*://*.')){{const d=p.slice(6).split('/')[0];const h=location.hostname;return h===d||h.endsWith('.'+d);}}return u.startsWith(p.replace(/\\*$/,''));}});if(!ok)return;\n{}\n}}catch(e){{}}}})();",
            pats_json, s.source
        );
        host.add_user_script(&wrapped, s.run_at_end, true);
    }
}
