#![deny(unsafe_op_in_unsafe_fn)]

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as TokioBufReader};
use tokio::net::UnixListener;
use tokio::sync::{oneshot, watch};

pub const DEFAULT_SOCKET_SYMLINK: &str = "/tmp/safarirust-agent.sock";

pub const SNAPSHOT_DOM_JS: &str = r#"(function(){
  const els = Array.from(document.querySelectorAll('a, button, input, select, textarea, [role="button"], [role="link"]'));
  const refs = [];
  let n = 1;
  for (const el of els) {
    const rect = el.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) continue;
    const tag = el.tagName.toLowerCase();
    const role = el.getAttribute('role') || (tag === 'a' ? 'link' : tag === 'button' ? 'button' : (el.type || tag));
    const label = (el.innerText || el.getAttribute('aria-label') || el.placeholder || el.name || el.value || '').replace(/\s+/g, ' ').trim().slice(0, 120);
    const val = (el.value !== undefined && tag !== 'button') ? String(el.value).slice(0, 120) : '';
    const ref_id = '@' + n;
    el.setAttribute('data-sr-ref', ref_id);
    refs.push({ ref_id, tag, role, label, value: val });
    n++;
    if (refs.length >= 200) break;
  }
  const text = (document.body ? document.body.innerText : '').replace(/\s+/g, ' ').trim().slice(0, 4000);
  return JSON.stringify({ url: location.href, title: document.title || '', text, refs });
})()"#;

pub fn click_element_js(target: &str) -> String {
    let lit = serde_json::to_string(target).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(function(){{
  const t = {lit};
  const el = t.startsWith('@')
    ? document.querySelector('[data-sr-ref="' + t.replace(/"/g, '') + '"]')
    : document.querySelector(t);
  if (!el) return 'not_found';
  el.scrollIntoView({{block: 'center', inline: 'nearest'}});
  el.focus && el.focus();
  el.click();
  return 'ok';
}})()"#
    )
}

pub fn fill_element_js(target: &str, value: &str) -> String {
    let target_lit = serde_json::to_string(target).unwrap_or_else(|_| "\"\"".to_string());
    let val_lit = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(function(){{
  const t = {target_lit};
  const v = {val_lit};
  const el = t.startsWith('@')
    ? document.querySelector('[data-sr-ref="' + t.replace(/"/g, '') + '"]')
    : document.querySelector(t);
  if (!el) return 'not_found';
  el.scrollIntoView({{block: 'center', inline: 'nearest'}});
  el.focus && el.focus();
  el.value = v;
  el.dispatchEvent(new Event('input', {{ bubbles: true }}));
  el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return 'ok';
}})()"#
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentStatus {
    pub active: bool,
    pub socket_path: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentRequest {
    #[serde(default = "default_req_id")]
    pub id: Value,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

fn default_req_id() -> Value {
    json!(1)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentResponse {
    pub id: Value,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl AgentResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Value, error: impl Into<String>) -> Self {
        Self {
            id,
            ok: false,
            result: None,
            error: Some(error.into()),
        }
    }
}

pub struct PendingAgentRequest {
    pub request: AgentRequest,
    reply: Option<oneshot::Sender<AgentResponse>>,
}

impl PendingAgentRequest {
    pub fn respond(mut self, response: AgentResponse) {
        if let Some(tx) = self.reply.take() {
            let _ = tx.send(response);
        }
    }
}

impl Drop for PendingAgentRequest {
    fn drop(&mut self) {
        if let Some(tx) = self.reply.take() {
            let _ = tx.send(AgentResponse::err(
                self.request.id.clone(),
                "request dropped before completion",
            ));
        }
    }
}

pub struct AgentBridge {
    socket_path: PathBuf,
    symlink_path: Option<PathBuf>,
    queue: Arc<Mutex<VecDeque<PendingAgentRequest>>>,
    shutdown_tx: watch::Sender<bool>,
}

impl AgentBridge {
    pub fn start_default() -> Result<Self> {
        let pid = std::process::id();
        let sock = PathBuf::from(format!("/tmp/safarirust-agent-{pid}.sock"));
        let sym = PathBuf::from(DEFAULT_SOCKET_SYMLINK);
        Self::start_at(sock, Some(sym))
    }

    pub fn start_at(socket_path: PathBuf, symlink_path: Option<PathBuf>) -> Result<Self> {
        if let Some(parent) = socket_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(&socket_path);
        if let Some(ref sym) = symlink_path {
            let _ = std::fs::remove_file(sym);
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(&socket_path, sym);
        }

        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<()>>();

        let queue_bg = queue.clone();
        let sock_bg = socket_path.clone();
        std::thread::Builder::new()
            .name("safarirust-agent-ipc".to_string())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!(e)));
                        return;
                    }
                };
                rt.block_on(async move {
                    let listener = match UnixListener::bind(&sock_bg) {
                        Ok(l) => {
                            let _ = ready_tx.send(Ok(()));
                            l
                        }
                        Err(e) => {
                            let _ = ready_tx.send(Err(anyhow::anyhow!(e)));
                            return;
                        }
                    };
                    loop {
                        tokio::select! {
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() {
                                    break;
                                }
                            }
                            accepted = listener.accept() => {
                                match accepted {
                                    Ok((stream, _)) => {
                                        let q = queue_bg.clone();
                                        tokio::spawn(async move {
                                            handle_client_stream(stream, q).await;
                                        });
                                    }
                                    Err(_) => break,
                                }
                            }
                        }
                    }
                });
            })
            .context("spawn agent IPC thread")?;

        ready_rx
            .recv_timeout(Duration::from_secs(3))
            .context("agent IPC startup timeout")??;

        Ok(Self {
            socket_path,
            symlink_path,
            queue,
            shutdown_tx,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn try_pop_all(&self) -> Vec<PendingAgentRequest> {
        let mut out = Vec::new();
        if let Ok(mut guard) = self.queue.try_lock() {
            while let Some(item) = guard.pop_front() {
                out.push(item);
            }
        }
        out
    }
}

impl Drop for AgentBridge {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        let _ = std::fs::remove_file(&self.socket_path);
        if let Some(ref sym) = self.symlink_path {
            if std::fs::read_link(sym).ok().as_ref() == Some(&self.socket_path) {
                let _ = std::fs::remove_file(sym);
            }
        }
    }
}

async fn handle_client_stream(
    stream: tokio::net::UnixStream,
    queue: Arc<Mutex<VecDeque<PendingAgentRequest>>>,
) {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = TokioBufReader::new(read_half);
    let mut line = String::new();
    loop {
        line.clear();
        let n = match reader.read_line(&mut line).await {
            Ok(n) => n,
            Err(_) => break,
        };
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: AgentRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let resp = AgentResponse::err(json!(null), format!("invalid JSON request: {e}"));
                let mut payload = serde_json::to_string(&resp).unwrap_or_default();
                payload.push('\n');
                if write_half.write_all(payload.as_bytes()).await.is_err() {
                    break;
                }
                continue;
            }
        };

        let req_id = req.id.clone();
        let (tx, rx) = oneshot::channel();
        {
            if let Ok(mut guard) = queue.lock() {
                guard.push_back(PendingAgentRequest {
                    request: req,
                    reply: Some(tx),
                });
            }
        }

        let resp = match tokio::time::timeout(Duration::from_secs(15), rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => AgentResponse::err(req_id, "agent handler canceled"),
            Err(_) => AgentResponse::err(req_id, "timed out waiting for main UI thread"),
        };

        let mut payload = serde_json::to_string(&resp).unwrap_or_default();
        payload.push('\n');
        if write_half.write_all(payload.as_bytes()).await.is_err() {
            break;
        }
        let _ = write_half.flush().await;
    }
}

pub fn send_raw_request(socket_path: &Path, req: &AgentRequest) -> Result<AgentResponse> {
    let mut stream = UnixStream::connect(socket_path)
        .with_context(|| format!("connect {}", socket_path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(16)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut reply_line = String::new();
    reader.read_line(&mut reply_line)?;
    let resp: AgentResponse =
        serde_json::from_str(reply_line.trim()).context("invalid AgentResponse JSON")?;
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as TokioBufReader};

    #[test]
    fn agent_protocol_js_builders_escape_safely() {
        let c = click_element_js("@12");
        assert!(c.contains("[data-sr-ref="));
        let f = fill_element_js("input[name='q']", "hello \"world\"");
        assert!(f.contains("\\\"world\\\""));
    }

    #[test]
    fn agent_unix_socket_bind_and_ipc_stream_roundtrip() {
        let sock = std::env::temp_dir().join(format!("safarirust_agent_bind_{}.sock", std::process::id()));
        {
            let bridge = AgentBridge::start_at(sock.clone(), None).unwrap();
            assert!(sock.exists());

            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let q = bridge.queue.clone();
            rt.block_on(async move {
                let (server_end, client_end) = tokio::net::UnixStream::pair().unwrap();
                let server_task = tokio::spawn(handle_client_stream(server_end, q));

                let (read_half, mut write_half) = client_end.into_split();
                let req = AgentRequest {
                    id: json!(42),
                    method: "status".to_string(),
                    params: json!({}),
                };
                let mut line = serde_json::to_string(&req).unwrap();
                line.push('\n');
                write_half.write_all(line.as_bytes()).await.unwrap();
                write_half.flush().await.unwrap();

                let mut drained = Vec::new();
                for _ in 0..50 {
                    drained = bridge.try_pop_all();
                    if !drained.is_empty() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(drained.len(), 1);
                let pending = drained.into_iter().next().unwrap();
                assert_eq!(pending.request.method, "status");
                let id = pending.request.id.clone();
                pending.respond(AgentResponse::ok(
                    id,
                    json!({ "active": true, "tab_count": 3 }),
                ));

                let mut reader = TokioBufReader::new(read_half);
                let mut reply = String::new();
                reader.read_line(&mut reply).await.unwrap();
                let resp: AgentResponse = serde_json::from_str(reply.trim()).unwrap();
                assert!(resp.ok);
                assert_eq!(resp.id, json!(42));
                assert_eq!(resp.result.unwrap()["tab_count"], 3);

                drop(write_half);
                drop(reader);
                let _ = server_task.await;
            });
        }
        assert!(!sock.exists(), "socket must be cleaned up on Drop");
    }
}
