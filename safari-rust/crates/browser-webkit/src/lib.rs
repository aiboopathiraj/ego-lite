#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CString;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;

use browser_core::{TabId, WindowId};
use browser_privacy::SerializableCookie;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{NSColor, NSColorSpace, NSImage, NSWorkspace};
use objc2_foundation::{
    ns_string, MainThreadMarker, NSArray, NSData, NSDate, NSDictionary, NSError, NSHTTPCookie,
    NSHTTPCookieDomain, NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath,
    NSHTTPCookiePropertyKey, NSHTTPCookieSecure, NSHTTPCookieValue, NSNumber, NSObject,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest, NSURLResponse,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKDownload, WKDownloadDelegate, WKFindConfiguration,
    WKFindResult, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponse, WKNavigationResponsePolicy, WKSnapshotConfiguration, WKUIDelegate,
    WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebpagePreferences,
    WKWebpagePreferencesUpgradeToHTTPSPolicy, WKWebsiteDataStore, WKWindowFeatures,
};

#[derive(Debug, Clone)]
pub struct NavigationPolicyDecision {
    pub allow: bool,
    pub allow_javascript: bool,
    pub allow_popups: bool,
    pub upgrade_https: bool,
}

impl Default for NavigationPolicyDecision {
    fn default() -> Self {
        Self {
            allow: true,
            allow_javascript: true,
            allow_popups: false,
            upgrade_https: false,
        }
    }
}

pub type PolicyChecker = Rc<Box<dyn Fn(&str) -> NavigationPolicyDecision>>;

#[derive(Debug, Clone)]
pub enum WebViewEvent {
    Started {
        window_id: WindowId,
        tab_id: TabId,
        url: String,
    },
    Committed {
        window_id: WindowId,
        tab_id: TabId,
        url: String,
        title: String,
        can_go_back: bool,
        can_go_forward: bool,
    },
    Finished {
        window_id: WindowId,
        tab_id: TabId,
        url: String,
        title: String,
        can_go_back: bool,
        can_go_forward: bool,
        theme_color_hex: Option<String>,
    },
    Failed {
        window_id: WindowId,
        tab_id: TabId,
        url: String,
        message: String,
    },
    OpenNewTabRequested {
        window_id: WindowId,
        url: String,
    },
    BlockedNavigation {
        window_id: WindowId,
        tab_id: TabId,
        url: String,
        reason: String,
    },
    DownloadStarted {
        download_id: String,
        url: String,
        filename: String,
        dest_path: String,
        total_bytes: i64,
    },
    DownloadFinished {
        download_id: String,
        dest_path: String,
    },
    DownloadFailed {
        download_id: String,
        message: String,
    },
}

pub type EventSink = Rc<RefCell<Box<dyn FnMut(WebViewEvent)>>>;
pub type RouteProvider = Rc<Box<dyn Fn(&str) -> (String, Vec<u8>)>>;

pub struct AppSchemeIvars {
    custom_pages: RefCell<HashMap<String, (String, Vec<u8>)>>,
    provider: RefCell<Option<RouteProvider>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = AppSchemeIvars]
    pub struct AppSchemeHandler;

    unsafe impl NSObjectProtocol for AppSchemeHandler {}

    unsafe impl WKURLSchemeHandler for AppSchemeHandler {
        #[unsafe(method(webView:startURLSchemeTask:))]
        unsafe fn start_url_scheme_task(
            &self,
            _web_view: &WKWebView,
            task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
            let req = unsafe { task.request() };
            let url_opt = req.URL();
            let raw_url = url_opt
                .as_ref()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_else(|| "app://start".to_string());

            let (mime, body) = self.render_route(&raw_url);
            let url_obj = url_opt.unwrap_or_else(|| {
                NSURL::URLWithString(ns_string!("app://start")).expect("valid fallback url")
            });
            let data = NSData::with_bytes(&body);
            let mime_ns = NSString::from_str(&mime);
            let enc = NSString::from_str("utf-8");
            let response = NSURLResponse::initWithURL_MIMEType_expectedContentLength_textEncodingName(
                NSURLResponse::alloc(),
                &url_obj,
                Some(&mime_ns),
                body.len() as isize,
                Some(&enc),
            );
            unsafe {
                task.didReceiveResponse(&response);
                task.didReceiveData(&data);
                task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        unsafe fn stop_url_scheme_task(
            &self,
            _web_view: &WKWebView,
            _task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
        }
    }
);

impl AppSchemeHandler {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(AppSchemeIvars {
            custom_pages: RefCell::new(HashMap::new()),
            provider: RefCell::new(None),
        });
        unsafe { msg_send![super(this), init] }
    }

    pub fn set_route_provider(&self, provider: RouteProvider) {
        *self.ivars().provider.borrow_mut() = Some(provider);
    }

    pub fn set_page(&self, route: impl Into<String>, mime: impl Into<String>, bytes: Vec<u8>) {
        self.ivars()
            .custom_pages
            .borrow_mut()
            .insert(route.into(), (mime.into(), bytes));
    }

    fn render_route(&self, raw_url: &str) -> (String, Vec<u8>) {
        let key = raw_url.split('?').next().unwrap_or(raw_url);
        if let Some((mime, bytes)) = self.ivars().custom_pages.borrow().get(key) {
            return (mime.clone(), bytes.clone());
        }
        if let Some(ref provider) = *self.ivars().provider.borrow() {
            return provider(raw_url);
        }
        if raw_url.starts_with("app://error") {
            let html = default_error_page_html(raw_url);
            return ("text/html".to_string(), html.into_bytes());
        }
        let html = default_start_page_html();
        ("text/html".to_string(), html.into_bytes())
    }
}

pub fn default_start_page_html() -> String {
    r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>Start Page</title></head>
<body><h1>SafariRust</h1></body></html>"#
        .to_string()
}

pub fn default_error_page_html(raw_url: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<title>Failed to Open Page</title>
<style>
  body {{
    font-family: -apple-system, BlinkMacSystemFont, sans-serif;
    background: #f6f6f6; color: #555;
    display: flex; align-items: center; justify-content: center;
    height: 100vh; margin: 0; text-align: center;
  }}
  @media (prefers-color-scheme: dark) {{
    body {{ background: #1c1c1e; color: #aeaeb2; }}
  }}
  .box {{ max-width: 560px; padding: 24px; }}
  h1 {{ font-size: 22px; color: inherit; margin-bottom: 10px; }}
  p {{ font-size: 13px; line-height: 1.5; word-break: break-all; }}
</style>
</head>
<body>
  <div class="box">
    <h1>SafariRust Blocked or Could Not Open Page</h1>
    <p><code>{}</code></p>
  </div>
</body>
</html>"#,
        raw_url.replace('<', "&lt;").replace('>', "&gt;")
    )
}

pub struct DelegateIvars {
    window_id: WindowId,
    tab_id: TabId,
    sink: EventSink,
    policy_checker: RefCell<Option<PolicyChecker>>,
    active_downloads: RefCell<HashMap<usize, (String, String)>>,
    next_download_seq: RefCell<u64>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    pub struct WebViewDelegate;

    unsafe impl NSObjectProtocol for WebViewDelegate {}

    unsafe impl WKNavigationDelegate for WebViewDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:preferences:decisionHandler:))]
        unsafe fn decide_policy_with_prefs(
            &self,
            _web_view: &WKWebView,
            navigation_action: &WKNavigationAction,
            preferences: &WKWebpagePreferences,
            decision_handler: &block2::DynBlock<
                dyn Fn(WKNavigationActionPolicy, NonNull<WKWebpagePreferences>),
            >,
        ) {
            let url = unsafe { navigation_action.request() }
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default();

            let dec = if let Some(ref chk) = *self.ivars().policy_checker.borrow() {
                chk(&url)
            } else {
                NavigationPolicyDecision::default()
            };

            unsafe {
                preferences.setAllowsContentJavaScript(dec.allow_javascript);
                if dec.upgrade_https {
                    preferences.setPreferredHTTPSNavigationPolicy(
                        WKWebpagePreferencesUpgradeToHTTPSPolicy::AutomaticFallbackToHTTP,
                    );
                }
            }

            let ptr = NonNull::from(preferences);
            if dec.allow {
                decision_handler.call((WKNavigationActionPolicy::Allow, ptr));
            } else {
                decision_handler.call((WKNavigationActionPolicy::Cancel, ptr));
                let ivars = self.ivars();
                (ivars.sink.borrow_mut())(WebViewEvent::BlockedNavigation {
                    window_id: ivars.window_id,
                    tab_id: ivars.tab_id,
                    url,
                    reason: "Blocked by Fraudulent Site Protection".to_string(),
                });
            }
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        unsafe fn decide_policy_for_navigation_response(
            &self,
            _web_view: &WKWebView,
            navigation_response: &WKNavigationResponse,
            decision_handler: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let policy = if unsafe { navigation_response.canShowMIMEType() } {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Download
            };
            decision_handler.call((policy,));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        unsafe fn nav_action_became_download(
            &self,
            _web_view: &WKWebView,
            _navigation_action: &WKNavigationAction,
            download: &WKDownload,
        ) {
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(self))) };
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        unsafe fn nav_response_became_download(
            &self,
            _web_view: &WKWebView,
            _navigation_response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(self))) };
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        unsafe fn did_start_provisional(
            &self,
            web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
        ) {
            let url = web_view_url(web_view);
            let ivars = self.ivars();
            (ivars.sink.borrow_mut())(WebViewEvent::Started {
                window_id: ivars.window_id,
                tab_id: ivars.tab_id,
                url,
            });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        unsafe fn did_commit(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let ivars = self.ivars();
            (ivars.sink.borrow_mut())(WebViewEvent::Committed {
                window_id: ivars.window_id,
                tab_id: ivars.tab_id,
                url: web_view_url(web_view),
                title: web_view_title(web_view),
                can_go_back: unsafe { web_view.canGoBack() },
                can_go_forward: unsafe { web_view.canGoForward() },
            });
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        unsafe fn did_finish(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let ivars = self.ivars();
            let theme_color_hex = unsafe { web_view.themeColor() }.and_then(|c| nscolor_to_hex(&c));
            (ivars.sink.borrow_mut())(WebViewEvent::Finished {
                window_id: ivars.window_id,
                tab_id: ivars.tab_id,
                url: web_view_url(web_view),
                title: web_view_title(web_view),
                can_go_back: unsafe { web_view.canGoBack() },
                can_go_forward: unsafe { web_view.canGoForward() },
                theme_color_hex,
            });
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        unsafe fn did_fail_provisional(
            &self,
            web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            if error.code() == -999 || error.code() == 102 {
                return;
            }
            let ivars = self.ivars();
            (ivars.sink.borrow_mut())(WebViewEvent::Failed {
                window_id: ivars.window_id,
                tab_id: ivars.tab_id,
                url: web_view_url(web_view),
                message: error.localizedDescription().to_string(),
            });
        }
    }

    unsafe impl WKDownloadDelegate for WebViewDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        unsafe fn decide_download_dest(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            suggested_filename: &NSString,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            let fname = suggested_filename.to_string();
            let dest = unique_download_path(&fname);
            let dest_str = dest.to_string_lossy().to_string();

            let url = unsafe { download.originalRequest() }
                .and_then(|r| r.URL())
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default();

            let total_bytes = response.expectedContentLength() as i64;

            let seq = {
                let mut g = self.ivars().next_download_seq.borrow_mut();
                *g += 1;
                *g
            };
            let did = format!("dl-{}-{seq}", self.ivars().tab_id);
            let ptr_key = (download as *const WKDownload) as usize;
            self.ivars()
                .active_downloads
                .borrow_mut()
                .insert(ptr_key, (did.clone(), dest_str.clone()));

            (self.ivars().sink.borrow_mut())(WebViewEvent::DownloadStarted {
                download_id: did,
                url,
                filename: fname,
                dest_path: dest_str.clone(),
                total_bytes,
            });

            let dest_url = NSURL::fileURLWithPath(&NSString::from_str(&dest_str));
            let raw_ptr = Retained::autorelease_return(dest_url);
            completion_handler.call((raw_ptr,));
        }

        #[unsafe(method(downloadDidFinish:))]
        unsafe fn download_did_finish(&self, download: &WKDownload) {
            let ptr_key = (download as *const WKDownload) as usize;
            if let Some((did, dest_path)) =
                self.ivars().active_downloads.borrow_mut().remove(&ptr_key)
            {
                apply_quarantine_xattr(&dest_path);
                (self.ivars().sink.borrow_mut())(WebViewEvent::DownloadFinished {
                    download_id: did,
                    dest_path,
                });
            }
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        unsafe fn download_did_fail(
            &self,
            download: &WKDownload,
            error: &NSError,
            _resume_data: Option<&NSData>,
        ) {
            let ptr_key = (download as *const WKDownload) as usize;
            if let Some((did, _)) =
                self.ivars().active_downloads.borrow_mut().remove(&ptr_key)
            {
                (self.ivars().sink.borrow_mut())(WebViewEvent::DownloadFailed {
                    download_id: did,
                    message: error.localizedDescription().to_string(),
                });
            }
        }
    }

    unsafe impl WKUIDelegate for WebViewDelegate {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        unsafe fn create_web_view(
            &self,
            _web_view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            navigation_action: &WKNavigationAction,
            _window_features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            let url = unsafe { navigation_action.request() }
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string());
            if let Some(u) = url {
                let ivars = self.ivars();
                (ivars.sink.borrow_mut())(WebViewEvent::OpenNewTabRequested {
                    window_id: ivars.window_id,
                    url: u,
                });
            }
            None
        }
    }
);

impl WebViewDelegate {
    pub fn new(
        mtm: MainThreadMarker,
        window_id: WindowId,
        tab_id: TabId,
        sink: EventSink,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars {
            window_id,
            tab_id,
            sink,
            policy_checker: RefCell::new(None),
            active_downloads: RefCell::new(HashMap::new()),
            next_download_seq: RefCell::new(0),
        });
        unsafe { msg_send![super(this), init] }
    }

    pub fn set_policy_checker(&self, checker: PolicyChecker) {
        *self.ivars().policy_checker.borrow_mut() = Some(checker);
    }
}

pub struct WebViewTabHost {
    pub web_view: Retained<WKWebView>,
    pub delegate: Retained<WebViewDelegate>,
    pub scheme_handler: Retained<AppSchemeHandler>,
}

impl WebViewTabHost {
    pub fn create(
        mtm: MainThreadMarker,
        window_id: WindowId,
        tab_id: TabId,
        is_private: bool,
        developer_extras: bool,
        sink: EventSink,
    ) -> Self {
        let store = if is_private {
            unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }
        } else {
            unsafe { WKWebsiteDataStore::defaultDataStore(mtm) }
        };
        Self::create_with_store(
            mtm,
            window_id,
            tab_id,
            store,
            developer_extras,
            0.0,
            sink,
        )
    }

    pub fn create_with_store(
        mtm: MainThreadMarker,
        window_id: WindowId,
        tab_id: TabId,
        store: Retained<WKWebsiteDataStore>,
        developer_extras: bool,
        minimum_font_size: f64,
        sink: EventSink,
    ) -> Self {
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        let ucc = unsafe { WKUserContentController::new(mtm) };
        unsafe { config.setUserContentController(&ucc) };
        unsafe { config.setWebsiteDataStore(&store) };

        let prefs = unsafe { config.preferences() };
        if minimum_font_size > 0.0 {
            unsafe { prefs.setMinimumFontSize(minimum_font_size) };
        }
        let key = NSString::from_str("developerExtrasEnabled");
        let val = NSNumber::new_bool(developer_extras);
        let obj: &AnyObject = val.as_ref();
        unsafe {
            let _: () = msg_send![&prefs, setValue: obj, forKey: &*key];
        }

        let scheme_handler = AppSchemeHandler::new(mtm);
        let proto_handler = ProtocolObject::from_ref(&*scheme_handler);
        unsafe { config.setURLSchemeHandler_forURLScheme(Some(proto_handler), ns_string!("app")) };

        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0));
        let web_view =
            unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config) };

        let delegate = WebViewDelegate::new(mtm, window_id, tab_id, sink);
        unsafe {
            web_view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            web_view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        }

        Self {
            web_view,
            delegate,
            scheme_handler,
        }
    }

    pub fn set_policy_checker(&self, checker: PolicyChecker) {
        self.delegate.set_policy_checker(checker);
    }

    pub fn apply_content_rule_list(&self, rule_list: Option<&WKContentRuleList>, enabled: bool) {
        let ucc = unsafe { self.web_view.configuration().userContentController() };
        unsafe { ucc.removeAllContentRuleLists() };
        if enabled {
            if let Some(rl) = rule_list {
                unsafe { ucc.addContentRuleList(rl) };
            }
        }
    }

    pub fn add_user_script(&self, source: &str, at_end: bool, main_frame_only: bool) {
        let mtm = MainThreadMarker::from(&*self.web_view);
        let ucc = unsafe { self.web_view.configuration().userContentController() };
        let time = if at_end {
            WKUserScriptInjectionTime::AtDocumentEnd
        } else {
            WKUserScriptInjectionTime::AtDocumentStart
        };
        let script = unsafe {
            WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &NSString::from_str(source),
                time,
                main_frame_only,
            )
        };
        unsafe { ucc.addUserScript(&script) };
    }

    pub fn load_url(&self, raw_url: &str) {
        let ns = NSString::from_str(raw_url);
        if let Some(url) = NSURL::URLWithString(&ns) {
            let req = NSURLRequest::requestWithURL(&url);
            unsafe {
                let _ = self.web_view.loadRequest(&req);
            }
        }
    }

    pub fn set_custom_user_agent(&self, ua: Option<&str>) {
        let ns = ua.map(NSString::from_str);
        unsafe {
            self.web_view.setCustomUserAgent(ns.as_deref());
        }
    }

    pub fn go_back(&self) {
        unsafe {
            let _ = self.web_view.goBack();
        }
    }

    pub fn go_forward(&self) {
        unsafe {
            let _ = self.web_view.goForward();
        }
    }

    pub fn reload(&self) {
        unsafe {
            let _ = self.web_view.reload();
        }
    }

    pub fn reload_from_origin(&self) {
        unsafe {
            let _ = self.web_view.reloadFromOrigin();
        }
    }

    pub fn stop_loading(&self) {
        unsafe {
            self.web_view.stopLoading();
        }
    }

    pub fn set_page_zoom(&self, zoom: f64) {
        unsafe {
            self.web_view.setPageZoom(zoom);
        }
    }

    pub fn page_zoom(&self) -> f64 {
        unsafe { self.web_view.pageZoom() }
    }

    pub fn estimated_progress(&self) -> f64 {
        unsafe { self.web_view.estimatedProgress() }
    }

    pub fn set_muted(&self, muted: bool) {
        if muted {
            let block = block2::RcBlock::new(|| {});
            unsafe {
                self.web_view
                    .pauseAllMediaPlaybackWithCompletionHandler(Some(&block));
            }
        }
        let js = format!(
            "document.querySelectorAll('video,audio').forEach(m=>{{m.muted={};if({})m.pause();}});",
            muted, muted
        );
        self.eval_js_fire_and_forget(&js);
    }

    pub fn eval_js_fire_and_forget(&self, script: &str) {
        let ns = NSString::from_str(script);
        unsafe {
            self.web_view.evaluateJavaScript_completionHandler(&ns, None);
        }
    }

    pub fn eval_js_string<F: Fn(Option<String>) + 'static>(&self, script: &str, cb: F) {
        let ns = NSString::from_str(script);
        let block = block2::RcBlock::new(move |val: *mut AnyObject, err: *mut NSError| {
            if !err.is_null() || val.is_null() {
                cb(None);
                return;
            }
            let obj = unsafe { &*val };
            let desc: Retained<NSString> = unsafe { msg_send![obj, description] };
            cb(Some(desc.to_string()));
        });
        unsafe {
            self.web_view
                .evaluateJavaScript_completionHandler(&ns, Some(&block));
        }
    }

    pub fn remove_all_user_scripts(&self) {
        let ucc = unsafe { self.web_view.configuration().userContentController() };
        unsafe { ucc.removeAllUserScripts() };
    }

    pub fn set_minimum_font_size(&self, size: f64) {
        let prefs = unsafe { self.web_view.configuration().preferences() };
        unsafe { prefs.setMinimumFontSize(size) };
    }

    #[allow(deprecated)]
    pub fn set_javascript_enabled(&self, enabled: bool) {
        let prefs = unsafe { self.web_view.configuration().preferences() };
        unsafe { prefs.setJavaScriptEnabled(enabled) };
    }

    pub fn find_text(&self, query: &str, backwards: bool) {
        self.find_text_with_options(query, backwards, false, |_| {});
    }

    pub fn find_text_with_options<F: Fn(bool) + 'static>(
        &self,
        query: &str,
        backwards: bool,
        case_sensitive: bool,
        cb: F,
    ) {
        let mtm = MainThreadMarker::from(&*self.web_view);
        let cfg = unsafe { WKFindConfiguration::new(mtm) };
        unsafe {
            cfg.setBackwards(backwards);
            cfg.setCaseSensitive(case_sensitive);
            cfg.setWraps(true);
        }
        let q = NSString::from_str(query);
        let block = block2::RcBlock::new(move |res: NonNull<WKFindResult>| {
            let found = unsafe { res.as_ref().matchFound() };
            cb(found);
        });
        unsafe {
            self.web_view
                .findString_withConfiguration_completionHandler(&q, Some(&cfg), &block);
        }
    }

    pub fn load_webarchive_bytes(&self, bytes: &[u8], base_url: &str) {
        let data = NSData::with_bytes(bytes);
        let mime = NSString::from_str("application/x-webarchive");
        let enc = NSString::from_str("utf-8");
        let url_ns = NSString::from_str(base_url);
        if let Some(url) = NSURL::URLWithString(&url_ns) {
            unsafe {
                let _ = self.web_view.loadData_MIMEType_characterEncodingName_baseURL(
                    &data,
                    &mime,
                    &enc,
                    &url,
                );
            }
        }
    }

    pub fn create_web_archive_data<F: Fn(Option<Vec<u8>>) + 'static>(&self, cb: F) {
        let block = block2::RcBlock::new(move |data: *mut NSData, _err: *mut NSError| {
            if data.is_null() {
                cb(None);
                return;
            }
            let d = unsafe { &*data };
            cb(Some(d.to_vec()));
        });
        unsafe {
            self.web_view
                .createWebArchiveDataWithCompletionHandler(&block);
        }
    }

    pub fn create_pdf_data<F: Fn(Option<Vec<u8>>) + 'static>(&self, cb: F) {
        let block = block2::RcBlock::new(move |data: *mut NSData, _err: *mut NSError| {
            if data.is_null() {
                cb(None);
                return;
            }
            let d = unsafe { &*data };
            cb(Some(d.to_vec()));
        });
        unsafe {
            self.web_view
                .createPDFWithConfiguration_completionHandler(None, &block);
        }
    }

    pub fn set_route_provider(&self, provider: RouteProvider) {
        self.scheme_handler.set_route_provider(provider);
    }

    pub fn take_snapshot<F: Fn(Option<Retained<NSImage>>) + 'static>(&self, cb: F) {
        let mtm = MainThreadMarker::from(&*self.web_view);
        let cfg = unsafe { WKSnapshotConfiguration::new(mtm) };
        let block = block2::RcBlock::new(move |img: *mut NSImage, _err: *mut NSError| {
            let retained = if img.is_null() {
                None
            } else {
                unsafe { Retained::retain(img) }
            };
            cb(retained);
        });
        unsafe {
            self.web_view
                .takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &block);
        }
    }

    pub fn set_developer_extras(&self, enabled: bool) {
        let prefs = unsafe { self.web_view.configuration().preferences() };
        let key = NSString::from_str("developerExtrasEnabled");
        let val = NSNumber::new_bool(enabled);
        let obj: &AnyObject = val.as_ref();
        unsafe {
            let _: () = msg_send![&prefs, setValue: obj, forKey: &*key];
        }
    }

    pub fn current_url(&self) -> String {
        web_view_url(&self.web_view)
    }

    pub fn current_title(&self) -> String {
        web_view_title(&self.web_view)
    }
}

pub fn compile_content_rule_list<F: Fn(Option<Retained<WKContentRuleList>>) + 'static>(
    mtm: MainThreadMarker,
    identifier: &str,
    encoded_json: &str,
    cb: F,
) {
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else {
        cb(None);
        return;
    };
    let id_ns = NSString::from_str(identifier);
    let json_ns = NSString::from_str(encoded_json);
    let block = block2::RcBlock::new(move |list: *mut WKContentRuleList, _err: *mut NSError| {
        let retained = if list.is_null() {
            None
        } else {
            unsafe { Retained::retain(list) }
        };
        cb(retained);
    });
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&id_ns),
            Some(&json_ns),
            Some(&block),
        );
    }
}

pub fn clear_default_website_data<F: Fn() + 'static>(mtm: MainThreadMarker, cb: F) {
    let store = unsafe { WKWebsiteDataStore::defaultDataStore(mtm) };
    clear_website_data_store(&store, cb);
}

pub fn clear_website_data_store<F: Fn() + 'static>(store: &WKWebsiteDataStore, cb: F) {
    let mtm = MainThreadMarker::from(store);
    let types = unsafe { WKWebsiteDataStore::allWebsiteDataTypes(mtm) };
    let since = NSDate::initWithTimeIntervalSinceReferenceDate(NSDate::alloc(), -63113904000.0);
    let block = block2::RcBlock::new(move || cb());
    unsafe {
        store.removeDataOfTypes_modifiedSince_completionHandler(&types, &since, &block);
    }
}

pub struct ProfileDataStorePool {
    stores: RefCell<HashMap<String, Retained<WKWebsiteDataStore>>>,
}

impl Default for ProfileDataStorePool {
    fn default() -> Self {
        Self::new()
    }
}

impl ProfileDataStorePool {
    pub fn new() -> Self {
        Self {
            stores: RefCell::new(HashMap::new()),
        }
    }

    pub fn store_for_profile(
        &self,
        mtm: MainThreadMarker,
        profile_id: &str,
        is_private: bool,
    ) -> Retained<WKWebsiteDataStore> {
        if is_private {
            return unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) };
        }
        if profile_id.is_empty() || profile_id == "default" {
            return unsafe { WKWebsiteDataStore::defaultDataStore(mtm) };
        }
        if let Some(existing) = self.stores.borrow().get(profile_id) {
            return existing.clone();
        }
        let isolated = unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) };
        self.stores
            .borrow_mut()
            .insert(profile_id.to_string(), isolated.clone());
        isolated
    }

    pub fn drop_profile(&self, profile_id: &str) {
        self.stores.borrow_mut().remove(profile_id);
    }
}

pub fn export_data_store_cookies<F: Fn(Vec<SerializableCookie>) + 'static>(
    store: &WKWebsiteDataStore,
    cb: F,
) {
    let cookie_store = unsafe { store.httpCookieStore() };
    let block = block2::RcBlock::new(move |arr: NonNull<NSArray<NSHTTPCookie>>| {
        let cookies_arr = unsafe { arr.as_ref() };
        let mut out = Vec::with_capacity(cookies_arr.len());
        for c in cookies_arr.iter() {
            let expires_epoch = c.expiresDate().map(|d| d.timeIntervalSince1970());
            out.push(SerializableCookie {
                name: c.name().to_string(),
                value: c.value().to_string(),
                domain: c.domain().to_string(),
                path: c.path().to_string(),
                expires_epoch,
                is_secure: c.isSecure(),
                is_http_only: c.isHTTPOnly(),
            });
        }
        cb(out);
    });
    unsafe { cookie_store.getAllCookies(&block) };
}

pub fn import_data_store_cookies<F: Fn() + 'static>(
    store: &WKWebsiteDataStore,
    cookies: &[SerializableCookie],
    cb: F,
) {
    let cookie_store = unsafe { store.httpCookieStore() };
    let mut built: Vec<Retained<NSHTTPCookie>> = Vec::with_capacity(cookies.len());
    for c in cookies {
        let k_name: &NSHTTPCookiePropertyKey = unsafe { NSHTTPCookieName };
        let k_val: &NSHTTPCookiePropertyKey = unsafe { NSHTTPCookieValue };
        let k_dom: &NSHTTPCookiePropertyKey = unsafe { NSHTTPCookieDomain };
        let k_path: &NSHTTPCookiePropertyKey = unsafe { NSHTTPCookiePath };
        let k_exp: &NSHTTPCookiePropertyKey = unsafe { NSHTTPCookieExpires };
        let k_sec: &NSHTTPCookiePropertyKey = unsafe { NSHTTPCookieSecure };

        let v_name = NSString::from_str(&c.name);
        let v_val = NSString::from_str(&c.value);
        let v_dom = NSString::from_str(&c.domain);
        let v_path = NSString::from_str(&c.path);
        let exp_date = c
            .expires_epoch
            .map(NSDate::dateWithTimeIntervalSince1970);

        let mut keys: Vec<&NSHTTPCookiePropertyKey> = vec![k_name, k_val, k_dom, k_path];
        let mut vals: Vec<&AnyObject> = vec![
            v_name.as_ref(),
            v_val.as_ref(),
            v_dom.as_ref(),
            v_path.as_ref(),
        ];
        if let Some(ref d) = exp_date {
            keys.push(k_exp);
            vals.push(d.as_ref());
        }
        let sec_str = NSString::from_str("TRUE");
        if c.is_secure {
            keys.push(k_sec);
            vals.push(sec_str.as_ref());
        }
        let dict = NSDictionary::<NSHTTPCookiePropertyKey, AnyObject>::from_slices(&keys, &vals);
        if let Some(cookie) = unsafe { NSHTTPCookie::cookieWithProperties(&dict) } {
            built.push(cookie);
        }
    }
    if built.is_empty() {
        cb();
        return;
    }
    let ns_arr = NSArray::from_retained_slice(&built);
    let block = block2::RcBlock::new(move || cb());
    unsafe {
        cookie_store.setCookies_completionHandler(&ns_arr, Some(&block));
    }
}

pub fn reveal_file_in_finder(path: &str) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let arr = NSArray::from_retained_slice(&[url]);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&arr);
}

fn unique_download_path(suggested: &str) -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let dl_dir = home.join("Downloads");
    let _ = std::fs::create_dir_all(&dl_dir);

    let safe_name = PathBuf::from(suggested)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "download.bin".to_string());

    let candidate = dl_dir.join(&safe_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = candidate
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    let ext = candidate
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..1000 {
        let alt = dl_dir.join(format!("{stem} ({i}){ext}"));
        if !alt.exists() {
            return alt;
        }
    }
    dl_dir.join(safe_name)
}

fn apply_quarantine_xattr(path: &str) {
    if let (Ok(c_path), Ok(c_key)) = (CString::new(path), CString::new("com.apple.quarantine")) {
        let val = b"0081;00000000;SafariRust;";
        unsafe {
            libc::setxattr(
                c_path.as_ptr(),
                c_key.as_ptr(),
                val.as_ptr() as *const libc::c_void,
                val.len(),
                0,
                0,
            );
        }
    }
}

pub fn nscolor_to_hex(color: &NSColor) -> Option<String> {
    let srgb = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let r = (srgb.redComponent().clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (srgb.greenComponent().clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (srgb.blueComponent().clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

pub fn hex_to_nscolor(hex: &str, alpha: f64) -> Option<Retained<NSColor>> {
    let s = hex.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()? as f64 / 255.0;
    let g = u8::from_str_radix(&s[2..4], 16).ok()? as f64 / 255.0;
    let b = u8::from_str_radix(&s[4..6], 16).ok()? as f64 / 255.0;
    Some(NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, alpha))
}

pub fn web_view_url(wv: &WKWebView) -> String {
    unsafe { wv.URL() }
        .and_then(|u| u.absoluteString())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

pub fn web_view_title(wv: &WKWebView) -> String {
    unsafe { wv.title() }
        .map(|s| s.to_string())
        .unwrap_or_default()
}
