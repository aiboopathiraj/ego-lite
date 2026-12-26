#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::RefCell;

use browser_core::{Profile, TabLayoutMode, WindowId};
use browser_privacy::{parse_userscript, UserScriptEntry};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn,
    NSFont, NSOpenPanel, NSPopUpButton, NSTextField, NSView, NSWindow, NSWindowDelegate,
    NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use crate::{now_ms, SharedApp};

pub struct PreferencesIvars {
    shared: SharedApp,
    window: Retained<NSWindow>,
    content_view: Retained<NSView>,
    pane: RefCell<usize>,
    new_profile_field: RefCell<Option<Retained<NSTextField>>>,
    search_popup: RefCell<Option<Retained<NSPopUpButton>>>,
    hibernate_popup: RefCell<Option<Retained<NSPopUpButton>>>,
    min_font_popup: RefCell<Option<Retained<NSPopUpButton>>>,
    profile_ids: RefCell<Vec<String>>,
    website_hosts: RefCell<Vec<String>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PreferencesIvars]
    pub struct PreferencesWindowController;

    unsafe impl NSObjectProtocol for PreferencesWindowController {}

    unsafe impl NSWindowDelegate for PreferencesWindowController {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {}
    }

    impl PreferencesWindowController {
        #[unsafe(method(onSelectPane:))]
        fn on_select_pane(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let idx: isize = unsafe { msg_send![btn, tag] };
            *self.ivars().pane.borrow_mut() = (idx.max(0) as usize).min(5);
            self.rebuild_pane();
        }

        #[unsafe(method(onTogglePrefCheck:))]
        fn on_toggle_pref_check(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let state: isize = unsafe { msg_send![btn, state] };
            let checked = state == NSControlStateValueOn;
            {
                let mut st = self.ivars().shared.borrow_mut();
                match tag {
                    1 => st.engine.prefs.preload_top_hit = checked,
                    2 => st.engine.prefs.show_color_in_compact_tab_bar = checked,
                    3 => st.engine.prefs.command_1_through_9_switches_tabs = checked,
                    4 => st.engine.prefs.content_blockers_enabled = checked,
                    5 => st.engine.prefs.fraudulent_site_warning = checked,
                    6 => st.engine.prefs.show_full_url = checked,
                    7 => st.engine.prefs.developer_menu_enabled = checked,
                    8 => st.engine.prefs.javascript_enabled = checked,
                    9 => st.engine.prefs.show_favorites_bar = checked,
                    10 => st.engine.prefs.show_status_bar = checked,
                    _ => {}
                }
                let _ = st.store.save_preferences(&st.engine.prefs);
            }
            self.sync_open_windows();
        }

        #[unsafe(method(onSelectSearchEngine:))]
        fn on_select_search_engine(&self, _sender: Option<&AnyObject>) {
            let idx = self
                .ivars()
                .search_popup
                .borrow()
                .as_ref()
                .map(|p| p.indexOfSelectedItem())
                .unwrap_or(0);
            let tpl = match idx {
                1 => "https://www.google.com/search?q={query}",
                2 => "https://kagi.com/search?q={query}",
                3 => "https://www.bing.com/search?q={query}",
                _ => "https://duckduckgo.com/?q={query}",
            };
            let mut st = self.ivars().shared.borrow_mut();
            st.engine.prefs.default_search_engine_template = tpl.to_string();
            let _ = st.store.save_preferences(&st.engine.prefs);
        }

        #[unsafe(method(onSelectTabLayout:))]
        fn on_select_tab_layout(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            {
                let mut st = self.ivars().shared.borrow_mut();
                st.engine.prefs.tab_layout = if tag == 1 {
                    TabLayoutMode::Compact
                } else {
                    TabLayoutMode::Separate
                };
                let _ = st.store.save_preferences(&st.engine.prefs);
            }
            self.sync_open_windows();
            self.rebuild_pane();
        }

        #[unsafe(method(onSelectHibernate:))]
        fn on_select_hibernate(&self, _sender: Option<&AnyObject>) {
            let idx = self
                .ivars()
                .hibernate_popup
                .borrow()
                .as_ref()
                .map(|p| p.indexOfSelectedItem())
                .unwrap_or(2);
            let secs = match idx {
                0 => 0,
                1 => 120,
                2 => 600,
                _ => 1800,
            };
            let mut st = self.ivars().shared.borrow_mut();
            st.engine.prefs.hibernate_after_secs = secs;
            let _ = st.store.save_preferences(&st.engine.prefs);
        }

        #[unsafe(method(onSelectMinFont:))]
        fn on_select_min_font(&self, _sender: Option<&AnyObject>) {
            let idx = self
                .ivars()
                .min_font_popup
                .borrow()
                .as_ref()
                .map(|p| p.indexOfSelectedItem())
                .unwrap_or(0);
            let sz = match idx {
                1 => 10.0,
                2 => 12.0,
                3 => 14.0,
                4 => 18.0,
                _ => 0.0,
            };
            {
                let mut st = self.ivars().shared.borrow_mut();
                st.engine.prefs.minimum_font_size = sz;
                let _ = st.store.save_preferences(&st.engine.prefs);
            }
            self.sync_open_windows();
        }

        #[unsafe(method(onCreateProfile:))]
        fn on_create_profile(&self, _sender: Option<&AnyObject>) {
            let name = self
                .ivars()
                .new_profile_field
                .borrow()
                .as_ref()
                .map(|f| f.stringValue().to_string())
                .unwrap_or_default();
            let clean = name.trim();
            if clean.is_empty() {
                return;
            }
            let slug: String = clean
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect();
            let id = if slug.is_empty() {
                format!("profile-{}", now_ms() % 10000)
            } else {
                slug
            };
            let colors = ["#30D158", "#FF9F0A", "#BF5AF2", "#FF375F", "#64D2FF"];
            {
                let mut st = self.ivars().shared.borrow_mut();
                let color = colors[st.engine.profiles.len() % colors.len()].to_string();
                let p = Profile {
                    id: id.clone(),
                    name: clean.to_string(),
                    icon_name: "person.crop.circle.fill".to_string(),
                    color_hex: color,
                    is_default: false,
                };
                let _ = st.store.upsert_profile(&p);
                st.engine.profiles = st.store.list_profiles().unwrap_or_else(|_| vec![Profile::default_profile()]);
            }
            self.rebuild_pane();
        }

        #[unsafe(method(onActivateProfileRow:))]
        fn on_activate_profile_row(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let pid = self
                .ivars()
                .profile_ids
                .borrow()
                .get(tag.max(0) as usize)
                .cloned();
            let Some(profile_id) = pid else { return };
            self.switch_focused_window_profile(&profile_id);
            self.rebuild_pane();
        }

        #[unsafe(method(onDeleteProfileRow:))]
        fn on_delete_profile_row(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let pid = self
                .ivars()
                .profile_ids
                .borrow()
                .get(tag.max(0) as usize)
                .cloned();
            let Some(profile_id) = pid else { return };
            if profile_id == "default" {
                return;
            }
            {
                let mut st = self.ivars().shared.borrow_mut();
                let _ = st.store.delete_profile(&profile_id);
                st.profile_stores.drop_profile(&profile_id);
                st.engine.profiles = st.store.list_profiles().unwrap_or_else(|_| vec![Profile::default_profile()]);
                if st.engine.prefs.active_profile_id == profile_id {
                    st.engine.prefs.active_profile_id = "default".to_string();
                    let _ = st.store.save_preferences(&st.engine.prefs);
                }
            }
            self.rebuild_pane();
        }

        #[unsafe(method(onRemoveWebsiteOverride:))]
        fn on_remove_website_override(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            let host = self
                .ivars()
                .website_hosts
                .borrow()
                .get(tag.max(0) as usize)
                .cloned();
            if let Some(h) = host {
                let _ = self.ivars().shared.borrow().store.delete_per_site(&h);
                self.sync_open_windows();
                self.rebuild_pane();
            }
        }

        #[unsafe(method(onClearAllWebsites:))]
        fn on_clear_all_websites(&self, _sender: Option<&AnyObject>) {
            let _ = self.ivars().shared.borrow().store.clear_all_per_site();
            self.sync_open_windows();
            self.rebuild_pane();
        }

        #[unsafe(method(onImportUserscript:))]
        fn on_import_userscript(&self, _sender: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setCanChooseFiles(true);
            panel.setCanChooseDirectories(false);
            if panel.runModal() == 1 {
                if let Some(url) = panel.URL() {
                    if let Some(p) = url.path() {
                        if let Ok(src) = std::fs::read_to_string(p.to_string()) {
                            let entry = parse_userscript(&src);
                            let mut st = self.ivars().shared.borrow_mut();
                            st.userscripts.retain(|u| u.name != entry.name);
                            st.userscripts.push(entry);
                            let _ = st.store.save_json_pref("userscripts", &st.userscripts);
                        }
                    }
                }
                self.sync_open_windows();
                self.rebuild_pane();
            }
        }

        #[unsafe(method(onToggleUserscript:))]
        fn on_toggle_userscript(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            {
                let mut st = self.ivars().shared.borrow_mut();
                if let Some(u) = st.userscripts.get_mut(tag.max(0) as usize) {
                    u.enabled = !u.enabled;
                }
                let _ = st.store.save_json_pref("userscripts", &st.userscripts);
            }
            self.sync_open_windows();
            self.rebuild_pane();
        }

        #[unsafe(method(onDeleteUserscript:))]
        fn on_delete_userscript(&self, sender: Option<&AnyObject>) {
            let Some(btn) = sender else { return };
            let tag: isize = unsafe { msg_send![btn, tag] };
            {
                let mut st = self.ivars().shared.borrow_mut();
                if (tag as usize) < st.userscripts.len() {
                    st.userscripts.remove(tag as usize);
                }
                let _ = st.store.save_json_pref("userscripts", &st.userscripts);
            }
            self.sync_open_windows();
            self.rebuild_pane();
        }
    }
);

impl PreferencesWindowController {
    pub fn new(mtm: MainThreadMarker, shared: SharedApp) -> Retained<Self> {
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(660.0, 440.0));
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("SafariRust Settings"));
        window.center();

        let root = window.contentView().expect("settings window contentView");
        let top_bar = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 386.0), NSSize::new(660.0, 54.0)),
        );
        top_bar.setWantsLayer(true);
        if let Some(layer) = top_bar.layer() {
            layer.setBackgroundColor(Some(&NSColor::controlBackgroundColor().CGColor()));
        }
        let content_view = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(660.0, 386.0)),
        );
        root.addSubview(&top_bar);
        root.addSubview(&content_view);

        let this = Self::alloc(mtm).set_ivars(PreferencesIvars {
            shared,
            window,
            content_view,
            pane: RefCell::new(0),
            new_profile_field: RefCell::new(None),
            search_popup: RefCell::new(None),
            hibernate_popup: RefCell::new(None),
            min_font_popup: RefCell::new(None),
            profile_ids: RefCell::new(Vec::new()),
            website_hosts: RefCell::new(Vec::new()),
        });
        let ctrl: Retained<Self> = unsafe { msg_send![super(this), init] };
        ctrl.ivars()
            .window
            .setDelegate(Some(ProtocolObject::from_ref(&*ctrl)));

        let target_obj: &AnyObject = ctrl.as_ref();
        let panes = ["General", "Tabs", "Privacy", "Profiles", "Websites", "Advanced"];
        for (idx, title) in panes.iter().enumerate() {
            let btn = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(title),
                    Some(target_obj),
                    Some(sel!(onSelectPane:)),
                    mtm,
                )
            };
            btn.setTag(idx as isize);
            btn.setFrame(NSRect::new(
                NSPoint::new(24.0 + idx as f64 * 102.0, 12.0),
                NSSize::new(96.0, 30.0),
            ));
            top_bar.addSubview(&btn);
        }

        ctrl.rebuild_pane();
        ctrl
    }

    pub fn show_pane(&self, pane_idx: usize) {
        *self.ivars().pane.borrow_mut() = pane_idx.min(5);
        self.rebuild_pane();
        self.ivars().window.makeKeyAndOrderFront(None);
    }

    fn sync_open_windows(&self) {
        let ctrls: Vec<_> = self
            .ivars()
            .shared
            .borrow()
            .windows
            .values()
            .cloned()
            .collect();
        for c in ctrls {
            c.apply_global_preferences_to_tabs();
        }
    }

    fn switch_focused_window_profile(&self, profile_id: &str) {
        let wid: Option<WindowId> = self.ivars().shared.borrow().windows.keys().next().copied();
        if let Some(w) = wid {
            let ctrl = self.ivars().shared.borrow().windows.get(&w).cloned();
            if let Some(c) = ctrl {
                c.switch_window_profile(profile_id);
            }
        }
    }

    fn rebuild_pane(&self) {
        let mtm = self.mtm();
        let target_obj: &AnyObject = self.as_ref();
        let view = &self.ivars().content_view;
        crate::window::clear_subviews(view);
        *self.ivars().new_profile_field.borrow_mut() = None;
        *self.ivars().search_popup.borrow_mut() = None;
        *self.ivars().hibernate_popup.borrow_mut() = None;
        *self.ivars().min_font_popup.borrow_mut() = None;

        let (prefs, profiles, websites, userscripts) = {
            let st = self.ivars().shared.borrow();
            (
                st.engine.prefs.clone(),
                st.store
                    .list_profiles()
                    .unwrap_or_else(|_| vec![Profile::default_profile()]),
                st.store.list_per_site().unwrap_or_default(),
                st.userscripts.clone(),
            )
        };

        let pane = *self.ivars().pane.borrow();
        match pane {
            0 => {
                // General
                let lbl = NSTextField::labelWithString(&NSString::from_str("Search Engine:"), mtm);
                lbl.setFrame(NSRect::new(NSPoint::new(40.0, 320.0), NSSize::new(140.0, 22.0)));
                let pop = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(NSPoint::new(190.0, 316.0), NSSize::new(220.0, 28.0)),
                    false,
                );
                for item in ["DuckDuckGo", "Google", "Kagi", "Bing"] {
                    pop.addItemWithTitle(&NSString::from_str(item));
                }
                let sel_idx = if prefs.default_search_engine_template.contains("google") {
                    1
                } else if prefs.default_search_engine_template.contains("kagi") {
                    2
                } else if prefs.default_search_engine_template.contains("bing") {
                    3
                } else {
                    0
                };
                pop.selectItemAtIndex(sel_idx);
                unsafe {
                    pop.setTarget(Some(target_obj));
                    pop.setAction(Some(sel!(onSelectSearchEngine:)));
                }
                *self.ivars().search_popup.borrow_mut() = Some(pop.clone());
                view.addSubview(&lbl);
                view.addSubview(&pop);

                add_checkbox(view, mtm, target_obj, "Preload Top Hit in Smart Search Field", 1, prefs.preload_top_hit, 272.0);
                add_checkbox(view, mtm, target_obj, "Show Favorites Bar", 9, prefs.show_favorites_bar, 240.0);
                add_checkbox(view, mtm, target_obj, "Show Status Bar", 10, prefs.show_status_bar, 208.0);
            }
            1 => {
                // Tabs
                let lbl = NSTextField::labelWithString(&NSString::from_str("Tab Layout Mode:"), mtm);
                lbl.setFrame(NSRect::new(NSPoint::new(40.0, 320.0), NSSize::new(140.0, 22.0)));
                view.addSubview(&lbl);

                let sep_btn = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str(if prefs.tab_layout == TabLayoutMode::Separate {
                            "● Separate"
                        } else {
                            "○ Separate"
                        }),
                        Some(target_obj),
                        Some(sel!(onSelectTabLayout:)),
                        mtm,
                    )
                };
                sep_btn.setTag(0);
                sep_btn.setFrame(NSRect::new(NSPoint::new(190.0, 316.0), NSSize::new(120.0, 28.0)));

                let cmp_btn = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str(if prefs.tab_layout == TabLayoutMode::Compact {
                            "● Compact"
                        } else {
                            "○ Compact"
                        }),
                        Some(target_obj),
                        Some(sel!(onSelectTabLayout:)),
                        mtm,
                    )
                };
                cmp_btn.setTag(1);
                cmp_btn.setFrame(NSRect::new(NSPoint::new(320.0, 316.0), NSSize::new(120.0, 28.0)));
                view.addSubview(&sep_btn);
                view.addSubview(&cmp_btn);

                add_checkbox(view, mtm, target_obj, "Show Color in Compact Tab Bar", 2, prefs.show_color_in_compact_tab_bar, 272.0);
                add_checkbox(view, mtm, target_obj, "Switch tabs with Command-1 through Command-9", 3, prefs.command_1_through_9_switches_tabs, 240.0);

                let hlbl = NSTextField::labelWithString(&NSString::from_str("Hibernate Inactive Tabs:"), mtm);
                hlbl.setFrame(NSRect::new(NSPoint::new(40.0, 198.0), NSSize::new(170.0, 22.0)));
                let hpop = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(NSPoint::new(220.0, 194.0), NSSize::new(180.0, 28.0)),
                    false,
                );
                for opt in ["Never", "After 2 minutes", "After 10 minutes", "After 30 minutes"] {
                    hpop.addItemWithTitle(&NSString::from_str(opt));
                }
                let h_idx = match prefs.hibernate_after_secs {
                    0 => 0,
                    1..=240 => 1,
                    241..=900 => 2,
                    _ => 3,
                };
                hpop.selectItemAtIndex(h_idx);
                unsafe {
                    hpop.setTarget(Some(target_obj));
                    hpop.setAction(Some(sel!(onSelectHibernate:)));
                }
                *self.ivars().hibernate_popup.borrow_mut() = Some(hpop.clone());
                view.addSubview(&hlbl);
                view.addSubview(&hpop);
            }
            2 => {
                // Privacy
                add_checkbox(view, mtm, target_obj, "Enable Native WebKit Content Blockers", 4, prefs.content_blockers_enabled, 320.0);
                add_checkbox(view, mtm, target_obj, "Warn When Visiting a Fraudulent Website", 5, prefs.fraudulent_site_warning, 284.0);
                let note = NSTextField::labelWithString(
                    &NSString::from_str("Custom Profiles isolate cookies via nonPersistentDataStore + AES-256-GCM vault."),
                    mtm,
                );
                note.setFrame(NSRect::new(NSPoint::new(40.0, 238.0), NSSize::new(580.0, 22.0)));
                view.addSubview(&note);
            }
            3 => {
                // Profiles
                let hdr = NSTextField::labelWithString(
                    &NSString::from_str("Profiles isolate browsing sessions, cookies, and encrypted vaults:"),
                    mtm,
                );
                hdr.setFont(Some(&NSFont::boldSystemFontOfSize(12.5)));
                hdr.setFrame(NSRect::new(NSPoint::new(28.0, 344.0), NSSize::new(600.0, 20.0)));
                view.addSubview(&hdr);

                let mut pids = Vec::new();
                for (i, p) in profiles.iter().take(6).enumerate() {
                    let y = 304.0 - i as f64 * 36.0;
                    let is_cur = p.id == prefs.active_profile_id;
                    let title = format!(
                        "{}{} ({})",
                        if is_cur { "● " } else { "" },
                        p.name,
                        if p.is_default { "Default" } else { &p.id }
                    );
                    let lbl = NSTextField::labelWithString(&NSString::from_str(&title), mtm);
                    lbl.setFrame(NSRect::new(NSPoint::new(28.0, y + 4.0), NSSize::new(300.0, 20.0)));
                    view.addSubview(&lbl);

                    let use_btn = unsafe {
                        NSButton::buttonWithTitle_target_action(
                            &NSString::from_str("Switch Window"),
                            Some(target_obj),
                            Some(sel!(onActivateProfileRow:)),
                            mtm,
                        )
                    };
                    use_btn.setTag(i as isize);
                    use_btn.setFrame(NSRect::new(NSPoint::new(340.0, y), NSSize::new(124.0, 26.0)));
                    view.addSubview(&use_btn);

                    if !p.is_default {
                        let del_btn = unsafe {
                            NSButton::buttonWithTitle_target_action(
                                &NSString::from_str("Delete"),
                                Some(target_obj),
                                Some(sel!(onDeleteProfileRow:)),
                                mtm,
                            )
                        };
                        del_btn.setTag(i as isize);
                        del_btn.setFrame(NSRect::new(NSPoint::new(474.0, y), NSSize::new(82.0, 26.0)));
                        view.addSubview(&del_btn);
                    }
                    pids.push(p.id.clone());
                }
                *self.ivars().profile_ids.borrow_mut() = pids;

                let name_field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
                name_field.setPlaceholderString(Some(&NSString::from_str("New profile name (e.g. Work)")));
                name_field.setFrame(NSRect::new(NSPoint::new(28.0, 24.0), NSSize::new(280.0, 26.0)));
                let create_btn = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str("+ Create Profile"),
                        Some(target_obj),
                        Some(sel!(onCreateProfile:)),
                        mtm,
                    )
                };
                create_btn.setFrame(NSRect::new(NSPoint::new(320.0, 22.0), NSSize::new(140.0, 28.0)));
                *self.ivars().new_profile_field.borrow_mut() = Some(name_field.clone());
                view.addSubview(&name_field);
                view.addSubview(&create_btn);
            }
            4 => {
                // Websites
                let hdr = NSTextField::labelWithString(
                    &NSString::from_str(&format!("Per-Website Overrides ({} saved hosts):", websites.len())),
                    mtm,
                );
                hdr.setFont(Some(&NSFont::boldSystemFontOfSize(12.5)));
                hdr.setFrame(NSRect::new(NSPoint::new(28.0, 344.0), NSSize::new(400.0, 20.0)));
                view.addSubview(&hdr);

                let clr = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str("Reset All Websites"),
                        Some(target_obj),
                        Some(sel!(onClearAllWebsites:)),
                        mtm,
                    )
                };
                clr.setFrame(NSRect::new(NSPoint::new(470.0, 340.0), NSSize::new(150.0, 26.0)));
                view.addSubview(&clr);

                let mut hosts = Vec::new();
                for (i, w) in websites.iter().take(7).enumerate() {
                    let y = 300.0 - i as f64 * 34.0;
                    let summary = format!(
                        "{}  —  Blockers: {}  •  Zoom: {}%  •  Reader: {}",
                        w.host,
                        if w.content_blockers_enabled { "On" } else { "Off" },
                        (w.page_zoom * 100.0).round() as i64,
                        if w.auto_reader { "On" } else { "Off" }
                    );
                    let lbl = NSTextField::labelWithString(&NSString::from_str(&summary), mtm);
                    lbl.setFrame(NSRect::new(NSPoint::new(28.0, y + 4.0), NSSize::new(470.0, 20.0)));
                    let rm = unsafe {
                        NSButton::buttonWithTitle_target_action(
                            &NSString::from_str("Reset"),
                            Some(target_obj),
                            Some(sel!(onRemoveWebsiteOverride:)),
                            mtm,
                        )
                    };
                    rm.setTag(i as isize);
                    rm.setFrame(NSRect::new(NSPoint::new(510.0, y), NSSize::new(80.0, 24.0)));
                    hosts.push(w.host.clone());
                    view.addSubview(&lbl);
                    view.addSubview(&rm);
                }
                *self.ivars().website_hosts.borrow_mut() = hosts;
            }
            _ => {
                // Advanced + Userscripts
                add_checkbox(view, mtm, target_obj, "Show full website address in Smart Search Field", 6, prefs.show_full_url, 336.0);
                add_checkbox(view, mtm, target_obj, "Show Develop menu in menu bar", 7, prefs.developer_menu_enabled, 304.0);
                add_checkbox(view, mtm, target_obj, "Enable JavaScript globally", 8, prefs.javascript_enabled, 272.0);

                let flbl = NSTextField::labelWithString(&NSString::from_str("Minimum Font Size:"), mtm);
                flbl.setFrame(NSRect::new(NSPoint::new(40.0, 232.0), NSSize::new(150.0, 22.0)));
                let fpop = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(NSPoint::new(196.0, 228.0), NSSize::new(140.0, 28.0)),
                    false,
                );
                for opt in ["None", "10 pt", "12 pt", "14 pt", "18 pt"] {
                    fpop.addItemWithTitle(&NSString::from_str(opt));
                }
                let fidx = if prefs.minimum_font_size >= 17.5 {
                    4
                } else if prefs.minimum_font_size >= 13.5 {
                    3
                } else if prefs.minimum_font_size >= 11.5 {
                    2
                } else if prefs.minimum_font_size >= 9.5 {
                    1
                } else {
                    0
                };
                fpop.selectItemAtIndex(fidx);
                unsafe {
                    fpop.setTarget(Some(target_obj));
                    fpop.setAction(Some(sel!(onSelectMinFont:)));
                }
                *self.ivars().min_font_popup.borrow_mut() = Some(fpop.clone());
                view.addSubview(&flbl);
                view.addSubview(&fpop);

                let uhdr = NSTextField::labelWithString(
                    &NSString::from_str(&format!("Userscripts ({} installed):", userscripts.len())),
                    mtm,
                );
                uhdr.setFont(Some(&NSFont::boldSystemFontOfSize(12.5)));
                uhdr.setFrame(NSRect::new(NSPoint::new(40.0, 186.0), NSSize::new(320.0, 20.0)));
                let add_u = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str("+ Import .user.js…"),
                        Some(target_obj),
                        Some(sel!(onImportUserscript:)),
                        mtm,
                    )
                };
                add_u.setFrame(NSRect::new(NSPoint::new(440.0, 182.0), NSSize::new(170.0, 26.0)));
                view.addSubview(&uhdr);
                view.addSubview(&add_u);

                for (i, u) in userscripts.iter().take(4).enumerate() {
                    let y = 144.0 - i as f64 * 32.0;
                    let row = format!(
                        "{} [{}]",
                        u.name,
                        u.match_patterns.join(", ")
                    );
                    let lbl = NSTextField::labelWithString(&NSString::from_str(&row), mtm);
                    lbl.setFrame(NSRect::new(NSPoint::new(40.0, y + 4.0), NSSize::new(380.0, 20.0)));
                    let tog = unsafe {
                        NSButton::buttonWithTitle_target_action(
                            &NSString::from_str(if u.enabled { "Disable" } else { "Enable" }),
                            Some(target_obj),
                            Some(sel!(onToggleUserscript:)),
                            mtm,
                        )
                    };
                    tog.setTag(i as isize);
                    tog.setFrame(NSRect::new(NSPoint::new(430.0, y), NSSize::new(84.0, 24.0)));
                    let del = unsafe {
                        NSButton::buttonWithTitle_target_action(
                            &NSString::from_str("Remove"),
                            Some(target_obj),
                            Some(sel!(onDeleteUserscript:)),
                            mtm,
                        )
                    };
                    del.setTag(i as isize);
                    del.setFrame(NSRect::new(NSPoint::new(522.0, y), NSSize::new(88.0, 24.0)));
                    view.addSubview(&lbl);
                    view.addSubview(&tog);
                    view.addSubview(&del);
                }
            }
        }
    }
}

fn add_checkbox(
    parent: &NSView,
    mtm: MainThreadMarker,
    target: &AnyObject,
    title: &str,
    tag: isize,
    checked: bool,
    y: f64,
) {
    let btn = unsafe {
        NSButton::checkboxWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(sel!(onTogglePrefCheck:)),
            mtm,
        )
    };
    btn.setTag(tag);
    btn.setState(if checked {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    btn.setFrame(NSRect::new(NSPoint::new(40.0, y), NSSize::new(540.0, 22.0)));
    parent.addSubview(&btn);
}

pub fn unused_userscript_check(_u: &UserScriptEntry) {}
