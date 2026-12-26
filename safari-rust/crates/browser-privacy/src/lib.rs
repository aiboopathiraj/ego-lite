use anyhow::{anyhow, Result};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebKitTrigger {
    #[serde(rename = "url-filter")]
    pub url_filter: String,
    #[serde(rename = "load-type", skip_serializing_if = "Option::is_none")]
    pub load_type: Option<Vec<String>>,
    #[serde(rename = "resource-type", skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebKitAction {
    #[serde(rename = "type")]
    pub action_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebKitContentRule {
    pub trigger: WebKitTrigger,
    pub action: WebKitAction,
}

pub const BUILTIN_TRACKER_RULES: &str = r#"
||doubleclick.net^$third-party
||googlesyndication.com^$third-party
||google-analytics.com^$third-party
||googletagmanager.com^$third-party
||adservice.google.com^$third-party
||connect.facebook.net^$third-party
||pixel.facebook.com^$third-party
||scorecardresearch.com^$third-party
||taboola.com^$third-party
||outbrain.com^$third-party
||criteo.com^$third-party
||quantserve.com^$third-party
||mixpanel.com^$third-party
||api.segment.io^$third-party
||static.hotjar.com^$third-party
||api.amplitude.com^$third-party
||bat.bing.com^$third-party
||ads.twitter.com^$third-party
||ads-api.twitter.com^$third-party
||analytics.tiktok.com^$third-party
##.sponsored-ad-banner
##.ad-container-wrapper
"#;

pub fn compile_easylist_to_webkit_json(raw_rules: &str) -> String {
    let mut rules = Vec::new();
    for line in raw_rules.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('[') {
            continue;
        }
        if let Some(selector) = trimmed.strip_prefix("##") {
            let sel = selector.trim();
            if !sel.is_empty() {
                rules.push(WebKitContentRule {
                    trigger: WebKitTrigger {
                        url_filter: ".*".to_string(),
                        load_type: None,
                        resource_type: None,
                    },
                    action: WebKitAction {
                        action_type: "css-display-none".to_string(),
                        selector: Some(sel.to_string()),
                    },
                });
            }
            continue;
        }
        if let Some(domain_part) = trimmed.strip_prefix("||") {
            let (domain, opts) = match domain_part.split_once('$') {
                Some((d, o)) => (d, o),
                None => (domain_part, ""),
            };
            let clean_domain = domain.trim_end_matches('^').trim();
            if clean_domain.is_empty() {
                continue;
            }
            let escaped = regex_escape_domain(clean_domain);
            let url_filter = format!("^https?://([a-z0-9-]+\\.)*{escaped}[/:?#]");
            let load_type = if opts.split(',').any(|o| o.trim() == "third-party") {
                Some(vec!["third-party".to_string()])
            } else {
                None
            };
            rules.push(WebKitContentRule {
                trigger: WebKitTrigger {
                    url_filter,
                    load_type,
                    resource_type: None,
                },
                action: WebKitAction {
                    action_type: "block".to_string(),
                    selector: None,
                },
            });
        }
    }
    if rules.is_empty() {
        rules.push(WebKitContentRule {
            trigger: WebKitTrigger {
                url_filter: "^https?://doubleclick\\.net/".to_string(),
                load_type: Some(vec!["third-party".to_string()]),
                resource_type: None,
            },
            action: WebKitAction {
                action_type: "block".to_string(),
                selector: None,
            },
        });
    }
    serde_json::to_string(&rules).unwrap_or_else(|_| "[]".to_string())
}

pub fn default_webkit_blocker_json() -> String {
    compile_easylist_to_webkit_json(BUILTIN_TRACKER_RULES)
}

fn regex_escape_domain(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        if ch == '.' {
            out.push_str("\\.");
        } else if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        }
    }
    out
}

#[derive(Debug, Default)]
pub struct SafeBrowsingChecker {
    blocked_prefixes: HashSet<[u8; 8]>,
}

impl SafeBrowsingChecker {
    pub fn with_defaults() -> Self {
        let mut checker = Self::default();
        for host in [
            "testsafebrowsing.appspot.com",
            "malware.testing.google.test",
            "phishing.safarirust.invalid",
        ] {
            checker.add_blocked_host(host);
        }
        checker
    }

    pub fn add_blocked_host(&mut self, host: &str) {
        self.blocked_prefixes
            .insert(hash_prefix_8(&host.trim().to_ascii_lowercase()));
    }

    pub fn is_url_flagged(&self, raw_url: &str) -> bool {
        let Ok(u) = url::Url::parse(raw_url) else {
            return false;
        };
        let Some(host) = u.host_str() else {
            return false;
        };
        let norm = host.trim_start_matches("www.").to_ascii_lowercase();
        let mut candidate = norm.as_str();
        loop {
            if self.blocked_prefixes.contains(&hash_prefix_8(candidate)) {
                return true;
            }
            match candidate.split_once('.') {
                Some((_, rest)) if rest.contains('.') => candidate = rest,
                _ => break,
            }
        }
        false
    }
}

fn hash_prefix_8(s: &str) -> [u8; 8] {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

pub struct VaultCrypto {
    key: LessSafeKey,
    rng: SystemRandom,
}

impl VaultCrypto {
    pub fn from_secret_bytes(secret: &[u8]) -> Result<Self> {
        let derived = Sha256::digest(secret);
        let unbound = UnboundKey::new(&AES_256_GCM, &derived)
            .map_err(|_| anyhow!("invalid AES-256-GCM key"))?;
        Ok(Self {
            key: LessSafeKey::new(unbound),
            rng: SystemRandom::new(),
        })
    }

    pub fn load_or_create_machine_key(data_dir: &Path) -> Result<Self> {
        let _ = std::fs::create_dir_all(data_dir);
        let key_path = data_dir.join("vault.key");
        let secret = if let Ok(bytes) = std::fs::read(&key_path) {
            if bytes.len() >= 32 {
                bytes
            } else {
                Sha256::digest(&bytes).to_vec()
            }
        } else {
            let mut raw = vec![0u8; 32];
            SystemRandom::new()
                .fill(&mut raw)
                .map_err(|_| anyhow!("vault rng fill failed"))?;
            let _ = std::fs::write(&key_path, &raw);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
            }
            raw
        };
        Self::from_secret_bytes(&secret)
    }

    pub fn seal_json<T: Serialize>(&self, val: &T) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(val)?;
        self.seal(&bytes)
    }

    pub fn open_json<T: DeserializeOwned>(&self, sealed: &[u8]) -> Result<T> {
        let plain = self.open(sealed)?;
        Ok(serde_json::from_slice(&plain)?)
    }

    pub fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let mut nonce_bytes = [0u8; 12];
        self.rng
            .fill(&mut nonce_bytes)
            .map_err(|_| anyhow!("rng fill failed"))?;
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut in_out = plaintext.to_vec();
        self.key
            .seal_in_place_append_tag(nonce, Aad::empty(), &mut in_out)
            .map_err(|_| anyhow!("aes seal failed"))?;
        let mut out = Vec::with_capacity(12 + in_out.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&in_out);
        Ok(out)
    }

    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        if sealed.len() < 12 + 16 {
            return Err(anyhow!("ciphertext too short"));
        }
        let mut nonce_bytes = [0u8; 12];
        nonce_bytes.copy_from_slice(&sealed[..12]);
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut buf = sealed[12..].to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::empty(), &mut buf)
            .map_err(|_| anyhow!("aes open failed"))?;
        Ok(plain.to_vec())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SerializableCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires_epoch: Option<f64>,
    pub is_secure: bool,
    pub is_http_only: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct UserAgentPreset {
    pub label: &'static str,
    pub user_agent: Option<&'static str>,
}

pub const USER_AGENT_PRESETS: &[UserAgentPreset] = &[
    UserAgentPreset {
        label: "Default (Safari — macOS)",
        user_agent: None,
    },
    UserAgentPreset {
        label: "Safari — iOS (iPhone)",
        user_agent: Some("Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1"),
    },
    UserAgentPreset {
        label: "Safari — iPadOS",
        user_agent: Some("Mozilla/5.0 (iPad; CPU OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1"),
    },
    UserAgentPreset {
        label: "Google Chrome — macOS",
        user_agent: Some("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36"),
    },
    UserAgentPreset {
        label: "Firefox — macOS",
        user_agent: Some("Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:130.0) Gecko/20100101 Firefox/130.0"),
    },
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserScriptEntry {
    pub name: String,
    pub match_patterns: Vec<String>,
    pub run_at_end: bool,
    pub enabled: bool,
    pub source: String,
}

pub fn parse_userscript(source: &str) -> UserScriptEntry {
    let mut name = "Untitled Userscript".to_string();
    let mut match_patterns = Vec::new();
    let mut run_at_end = true;

    for line in source.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("//") {
            let meta = rest.trim();
            if let Some(v) = meta.strip_prefix("@name") {
                let n = v.trim();
                if !n.is_empty() {
                    name = n.to_string();
                }
            } else if let Some(v) = meta.strip_prefix("@match") {
                let m = v.trim();
                if !m.is_empty() {
                    match_patterns.push(m.to_string());
                }
            } else if let Some(v) = meta.strip_prefix("@run-at") {
                run_at_end = !v.trim().eq_ignore_ascii_case("document-start");
            }
        }
    }
    if match_patterns.is_empty() {
        match_patterns.push("*://*/*".to_string());
    }
    UserScriptEntry {
        name,
        match_patterns,
        run_at_end,
        enabled: true,
        source: source.to_string(),
    }
}

pub fn userscript_matches_url(script: &UserScriptEntry, raw_url: &str) -> bool {
    if !script.enabled {
        return false;
    }
    for pat in &script.match_patterns {
        if pat == "*://*/*" || pat == "<all_urls>" {
            return raw_url.starts_with("http://") || raw_url.starts_with("https://");
        }
        if let Some(host_pat) = pat.strip_prefix("*://*.") {
            let host_only = host_pat.split('/').next().unwrap_or("");
            if let Ok(u) = url::Url::parse(raw_url) {
                if let Some(h) = u.host_str() {
                    if h == host_only || h.ends_with(&format!(".{host_only}")) {
                        return true;
                    }
                }
            }
        } else if let Some(prefix) = pat.strip_suffix('*') {
            if raw_url.starts_with(prefix) {
                return true;
            }
        } else if pat == raw_url {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easylist_compiler_produces_valid_webkit_json() {
        let json = default_webkit_blocker_json();
        let parsed: Vec<WebKitContentRule> = serde_json::from_str(&json).unwrap();
        assert!(parsed.len() >= 15);
        assert!(parsed
            .iter()
            .any(|r| r.trigger.url_filter.contains("doubleclick\\.net")));
        assert!(parsed
            .iter()
            .any(|r| r.action.action_type == "css-display-none"));
    }

    #[test]
    fn safebrowsing_and_vault_roundtrip() {
        let mut sb = SafeBrowsingChecker::with_defaults();
        assert!(sb.is_url_flagged("https://testsafebrowsing.appspot.com/s/phishing.html"));
        assert!(!sb.is_url_flagged("https://example.com"));
        sb.add_blocked_host("evil.example");
        assert!(sb.is_url_flagged("https://sub.evil.example/login"));

        let crypto = VaultCrypto::from_secret_bytes(b"safarirust-profile-secret").unwrap();
        let sealed = crypto.seal(b"session=abc; HttpOnly").unwrap();
        let opened = crypto.open(&sealed).unwrap();
        assert_eq!(opened, b"session=abc; HttpOnly");
    }

    #[test]
    fn userscript_parser_and_matcher() {
        let src = "// ==UserScript==\n// @name Dark Fix\n// @match *://*.example.com/*\n// @run-at document-start\n// ==/UserScript==\nconsole.log(1);";
        let script = parse_userscript(src);
        assert_eq!(script.name, "Dark Fix");
        assert!(!script.run_at_end);
        assert!(userscript_matches_url(&script, "https://docs.example.com/a"));
        assert!(!userscript_matches_url(&script, "https://other.org/"));
    }

    #[test]
    fn cookie_vault_seal_open_roundtrip() {
        let dir = std::env::temp_dir().join(format!("safarirust_vault_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let crypto = VaultCrypto::load_or_create_machine_key(&dir).unwrap();
        let cookies = vec![SerializableCookie {
            name: "sid".to_string(),
            value: "secret-token-123".to_string(),
            domain: ".example.com".to_string(),
            path: "/".to_string(),
            expires_epoch: Some(1_893_456_000.0),
            is_secure: true,
            is_http_only: true,
        }];
        let sealed = crypto.seal_json(&cookies).unwrap();
        let crypto2 = VaultCrypto::load_or_create_machine_key(&dir).unwrap();
        let restored: Vec<SerializableCookie> = crypto2.open_json(&sealed).unwrap();
        assert_eq!(cookies, restored);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
