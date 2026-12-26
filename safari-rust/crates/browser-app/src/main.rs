use std::path::PathBuf;

use browser_agent::{send_raw_request, AgentRequest, DEFAULT_SOCKET_SYMLINK};
use browser_core::{normalize_user_input_to_url, BrowserPreferences};
use serde_json::{json, Value};

fn main() {
    tracing_subscriber::fmt::init();
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "SafariRust — Pure AppKit + WKWebView macOS Browser\n\
             Usage:\n  \
             safari-rust [URL]                 Launch browser GUI window\n  \
             safari-rust --ipc METHOD [JSON]   Call running browser over UNIX socket IPC\n\n\
             IPC Methods:\n  \
             status, list_tabs, new_tab, goto, snapshot, click, fill, eval, screenshot, close_tab, handoff\n\
             Socket: SAFARIRUST_SOCKET or {DEFAULT_SOCKET_SYMLINK}"
        );
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--ipc") {
        let method = args.get(pos + 1).cloned().unwrap_or_else(|| "status".to_string());
        let params: Value = args
            .get(pos + 2)
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_else(|| json!({}));
        let sock = std::env::var_os("SAFARIRUST_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SOCKET_SYMLINK));
        let req = AgentRequest {
            id: json!(1),
            method,
            params,
        };
        match send_raw_request(&sock, &req) {
            Ok(resp) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&resp).unwrap_or_default()
                );
                if !resp.ok {
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("IPC error ({}): {e}", sock.display());
                std::process::exit(2);
            }
        }
        return;
    }

    let prefs = BrowserPreferences::default();
    let raw_arg = args.iter().find(|a| !a.starts_with('-')).cloned();
    let initial_url = match raw_arg {
        Some(raw) => normalize_user_input_to_url(&raw, &prefs.default_search_engine_template),
        None => "app://start".to_string(),
    };
    browser_ui_appkit::run_browser_app(initial_url);
}
