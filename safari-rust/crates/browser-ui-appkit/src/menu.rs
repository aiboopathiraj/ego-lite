#![deny(unsafe_op_in_unsafe_fn)]

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{sel, MainThreadOnly};
use objc2_app_kit::{NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::{MainThreadMarker, NSString};

pub fn build_safari_main_menu(mtm: MainThreadMarker, app_target: &AnyObject) -> Retained<NSMenu> {
    let root = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("MainMenu"));

    // Safari (App) Menu
    let app_menu = new_menu(mtm, "SafariRust");
    add_item(&app_menu, mtm, "About SafariRust", None, sel!(orderFrontStandardAboutPanel:), "", NSEventModifierFlags::empty());
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&app_menu, mtm, "Settings…", Some(app_target), sel!(showPreferences:), ",", NSEventModifierFlags::Command);
    add_item(&app_menu, mtm, "Settings for This Website…", Some(app_target), sel!(showPerSiteSettings:), "", NSEventModifierFlags::empty());
    add_item(&app_menu, mtm, "Manage Profiles…", Some(app_target), sel!(showProfilesSettings:), "", NSEventModifierFlags::empty());
    add_item(&app_menu, mtm, "Clear History…", Some(app_target), sel!(clearHistory:), "", NSEventModifierFlags::empty());
    add_item(&app_menu, mtm, "Clear Website Data…", Some(app_target), sel!(clearWebsiteData:), "", NSEventModifierFlags::empty());
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&app_menu, mtm, "Hide SafariRust", None, sel!(hide:), "h", NSEventModifierFlags::Command);
    add_item(&app_menu, mtm, "Hide Others", None, sel!(hideOtherApplications:), "h", NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(&app_menu, mtm, "Show All", None, sel!(unhideAllApplications:), "", NSEventModifierFlags::empty());
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&app_menu, mtm, "Quit SafariRust", None, sel!(terminate:), "q", NSEventModifierFlags::Command);
    attach_submenu(&root, mtm, "SafariRust", &app_menu);

    // File Menu
    let file_menu = new_menu(mtm, "File");
    add_item(&file_menu, mtm, "New Window", Some(app_target), sel!(newWindow:), "n", NSEventModifierFlags::Command);
    add_item(&file_menu, mtm, "New Private Window", Some(app_target), sel!(newPrivateWindow:), "n", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    add_item(&file_menu, mtm, "New Tab", Some(app_target), sel!(newTab:), "t", NSEventModifierFlags::Command);
    add_item(&file_menu, mtm, "New Tab at End", Some(app_target), sel!(newTabAtEnd:), "t", NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(&file_menu, mtm, "Open Location…", Some(app_target), sel!(openLocation:), "l", NSEventModifierFlags::Command);
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&file_menu, mtm, "Close Tab", Some(app_target), sel!(closeCurrentTab:), "w", NSEventModifierFlags::Command);
    add_item(&file_menu, mtm, "Close Other Tabs", Some(app_target), sel!(closeOtherTabs:), "w", NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(&file_menu, mtm, "Close Window", None, sel!(performClose:), "w", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&file_menu, mtm, "Import Bookmarks HTML…", Some(app_target), sel!(importBookmarksHtml:), "", NSEventModifierFlags::empty());
    add_item(&file_menu, mtm, "Export Bookmarks HTML…", Some(app_target), sel!(exportBookmarksHtml:), "", NSEventModifierFlags::empty());
    add_item(&file_menu, mtm, "Export as PDF…", Some(app_target), sel!(exportPdf:), "", NSEventModifierFlags::empty());
    attach_submenu(&root, mtm, "File", &file_menu);

    // Edit Menu
    let edit_menu = new_menu(mtm, "Edit");
    add_item(&edit_menu, mtm, "Undo", None, sel!(undo:), "z", NSEventModifierFlags::Command);
    add_item(&edit_menu, mtm, "Redo", None, sel!(redo:), "z", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&edit_menu, mtm, "Cut", None, sel!(cut:), "x", NSEventModifierFlags::Command);
    add_item(&edit_menu, mtm, "Copy", None, sel!(copy:), "c", NSEventModifierFlags::Command);
    add_item(&edit_menu, mtm, "Paste", None, sel!(paste:), "v", NSEventModifierFlags::Command);
    add_item(&edit_menu, mtm, "Select All", None, sel!(selectAll:), "a", NSEventModifierFlags::Command);
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));

    let find_sub = new_menu(mtm, "Find");
    add_item(&find_sub, mtm, "Find…", Some(app_target), sel!(showFindBanner:), "f", NSEventModifierFlags::Command);
    add_item(&find_sub, mtm, "Find Next", Some(app_target), sel!(findNextMatch:), "g", NSEventModifierFlags::Command);
    add_item(&find_sub, mtm, "Find Previous", Some(app_target), sel!(findPrevMatch:), "g", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    add_item(&find_sub, mtm, "Use Selection for Find", Some(app_target), sel!(useSelectionForFind:), "e", NSEventModifierFlags::Command);
    attach_submenu(&edit_menu, mtm, "Find", &find_sub);
    attach_submenu(&root, mtm, "Edit", &edit_menu);

    // View Menu
    let view_menu = new_menu(mtm, "View");
    add_item(&view_menu, mtm, "Show Favorites Bar", Some(app_target), sel!(toggleFavoritesBar:), "b", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    add_item(&view_menu, mtm, "Show Status Bar", Some(app_target), sel!(toggleStatusBar:), "/", NSEventModifierFlags::Command);
    add_item(&view_menu, mtm, "Show Sidebar", Some(app_target), sel!(toggleSidebar:), "l", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    add_item(&view_menu, mtm, "Show Bookmarks Sidebar", Some(app_target), sel!(showBookmarksSidebar:), "1", NSEventModifierFlags::Command | NSEventModifierFlags::Control);
    add_item(&view_menu, mtm, "Show Reading List Sidebar", Some(app_target), sel!(showReadingListSidebar:), "2", NSEventModifierFlags::Command | NSEventModifierFlags::Control);
    add_item(&view_menu, mtm, "Show Downloads", Some(app_target), sel!(showDownloads:), "l", NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(&view_menu, mtm, "Show Reader", Some(app_target), sel!(toggleReaderMode:), "r", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    add_item(&view_menu, mtm, "Reader Appearance…", Some(app_target), sel!(showReaderAppearance:), "", NSEventModifierFlags::empty());
    add_item(&view_menu, mtm, "Toggle Compact / Separate Tab Bar", Some(app_target), sel!(toggleTabLayout:), "", NSEventModifierFlags::empty());
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&view_menu, mtm, "Show Tab Overview", Some(app_target), sel!(toggleVisualTabOverview:), "\\", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&view_menu, mtm, "Stop", Some(app_target), sel!(stopLoading:), ".", NSEventModifierFlags::Command);
    add_item(&view_menu, mtm, "Reload Page", Some(app_target), sel!(reloadPage:), "r", NSEventModifierFlags::Command);
    add_item(&view_menu, mtm, "Reload Page From Origin", Some(app_target), sel!(reloadFromOrigin:), "r", NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(&view_menu, mtm, "Reload Without Content Blockers", Some(app_target), sel!(reloadWithoutContentBlockers:), "", NSEventModifierFlags::empty());
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&view_menu, mtm, "Actual Size", Some(app_target), sel!(zoomActualSize:), "0", NSEventModifierFlags::Command);
    add_item(&view_menu, mtm, "Zoom In", Some(app_target), sel!(zoomIn:), "+", NSEventModifierFlags::Command);
    add_item(&view_menu, mtm, "Zoom Out", Some(app_target), sel!(zoomOut:), "-", NSEventModifierFlags::Command);
    attach_submenu(&root, mtm, "View", &view_menu);

    // History Menu
    let hist_menu = new_menu(mtm, "History");
    add_item(&hist_menu, mtm, "Back", Some(app_target), sel!(goBack:), "[", NSEventModifierFlags::Command);
    add_item(&hist_menu, mtm, "Forward", Some(app_target), sel!(goForward:), "]", NSEventModifierFlags::Command);
    add_item(&hist_menu, mtm, "Show Start Page", Some(app_target), sel!(showStartPage:), "", NSEventModifierFlags::empty());
    add_item(&hist_menu, mtm, "Show All History", Some(app_target), sel!(showHistoryPage:), "y", NSEventModifierFlags::Command);
    add_item(&hist_menu, mtm, "Reopen Last Closed Tab", Some(app_target), sel!(reopenClosedTab:), "t", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    hist_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&hist_menu, mtm, "Clear History…", Some(app_target), sel!(clearHistory:), "", NSEventModifierFlags::empty());
    attach_submenu(&root, mtm, "History", &hist_menu);

    // Bookmarks Menu
    let bm_menu = new_menu(mtm, "Bookmarks");
    add_item(&bm_menu, mtm, "Show Bookmarks", Some(app_target), sel!(showBookmarksSidebar:), "", NSEventModifierFlags::empty());
    add_item(&bm_menu, mtm, "Add Bookmark…", Some(app_target), sel!(addBookmark:), "d", NSEventModifierFlags::Command);
    add_item(&bm_menu, mtm, "Add to Reading List", Some(app_target), sel!(addToReadingList:), "d", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
    attach_submenu(&root, mtm, "Bookmarks", &bm_menu);

    // Window Menu
    let win_menu = new_menu(mtm, "Window");
    add_item(&win_menu, mtm, "Minimize", None, sel!(performMiniaturize:), "m", NSEventModifierFlags::Command);
    add_item(&win_menu, mtm, "Zoom", None, sel!(performZoom:), "", NSEventModifierFlags::empty());
    win_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&win_menu, mtm, "Show Next Tab", Some(app_target), sel!(selectNextTab:), "\t", NSEventModifierFlags::Control);
    add_item(&win_menu, mtm, "Show Previous Tab", Some(app_target), sel!(selectPreviousTab:), "\t", NSEventModifierFlags::Control | NSEventModifierFlags::Shift);
    win_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&win_menu, mtm, "Pin / Unpin Current Tab", Some(app_target), sel!(pinCurrentTab:), "", NSEventModifierFlags::empty());
    add_item(&win_menu, mtm, "Mute Current Tab", Some(app_target), sel!(muteCurrentTab:), "", NSEventModifierFlags::empty());
    add_item(&win_menu, mtm, "Mute Other Tabs", Some(app_target), sel!(muteOtherTabs:), "", NSEventModifierFlags::empty());
    add_item(&win_menu, mtm, "Move Tab to New Window", Some(app_target), sel!(moveTabToNewWindow:), "", NSEventModifierFlags::empty());
    add_item(&win_menu, mtm, "Merge All Windows", Some(app_target), sel!(mergeAllWindows:), "", NSEventModifierFlags::empty());
    add_item(&win_menu, mtm, "Hibernate Inactive Tabs Now", Some(app_target), sel!(hibernateInactiveTabs:), "", NSEventModifierFlags::empty());
    win_menu.addItem(&NSMenuItem::separatorItem(mtm));

    let sort_sub = new_menu(mtm, "Arrange Tabs By");
    add_item(&sort_sub, mtm, "Title", Some(app_target), sel!(sortTabsByTitle:), "", NSEventModifierFlags::empty());
    add_item(&sort_sub, mtm, "Website", Some(app_target), sel!(sortTabsByWebsite:), "", NSEventModifierFlags::empty());
    attach_submenu(&win_menu, mtm, "Arrange Tabs By", &sort_sub);

    for n in 1..=9isize {
        let key = format!("{n}");
        let label = if n == 9 { "Last Tab".to_string() } else { format!("Tab {n}") };
        let item = add_item(&win_menu, mtm, &label, Some(app_target), sel!(selectTabShortcut:), &key, NSEventModifierFlags::Command);
        item.setTag(n);
    }
    attach_submenu(&root, mtm, "Window", &win_menu);

    // Develop Menu
    let dev_menu = new_menu(mtm, "Develop");
    add_item(&dev_menu, mtm, "Show Web Inspector", Some(app_target), sel!(toggleWebInspector:), "i", NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(&dev_menu, mtm, "Empty Caches", Some(app_target), sel!(emptyCaches:), "e", NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add_item(&dev_menu, mtm, "Toggle JavaScript (Global)", Some(app_target), sel!(toggleGlobalJavaScript:), "", NSEventModifierFlags::empty());
    dev_menu.addItem(&NSMenuItem::separatorItem(mtm));

    let ua_sub = new_menu(mtm, "User Agent");
    for (idx, preset) in browser_privacy::USER_AGENT_PRESETS.iter().enumerate() {
        let item = add_item(&ua_sub, mtm, preset.label, Some(app_target), sel!(selectUserAgentPreset:), "", NSEventModifierFlags::empty());
        item.setTag(idx as isize);
    }
    attach_submenu(&dev_menu, mtm, "User Agent", &ua_sub);

    dev_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&dev_menu, mtm, "Import Userscript (.user.js)…", Some(app_target), sel!(importUserscript:), "", NSEventModifierFlags::empty());
    add_item(&dev_menu, mtm, "Manage Userscripts…", Some(app_target), sel!(showAdvancedSettings:), "", NSEventModifierFlags::empty());
    dev_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(&dev_menu, mtm, "Release Agent Automation", Some(app_target), sel!(handoffAutomation:), "", NSEventModifierFlags::empty());
    attach_submenu(&root, mtm, "Develop", &dev_menu);

    root
}

fn new_menu(mtm: MainThreadMarker, title: &str) -> Retained<NSMenu> {
    NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title))
}

fn attach_submenu(parent: &NSMenu, mtm: MainThreadMarker, title: &str, sub: &NSMenu) {
    let holder = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            None,
            &NSString::from_str(""),
        )
    };
    holder.setSubmenu(Some(sub));
    parent.addItem(&holder);
}

fn add_item(
    menu: &NSMenu,
    mtm: MainThreadMarker,
    title: &str,
    target: Option<&AnyObject>,
    action: Sel,
    key_eq: &str,
    mods: NSEventModifierFlags,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key_eq),
        )
    };
    unsafe { item.setTarget(target) };
    if !key_eq.is_empty() {
        item.setKeyEquivalentModifierMask(mods);
    }
    menu.addItem(&item);
    item
}
