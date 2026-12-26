use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize)]
pub struct ParamDoc {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Option<String>,
    pub description: Option<String>,
    pub optional: bool,
    pub rest: bool,
    pub default: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HelperDoc {
    pub name: String,
    pub signature: String,
    pub description: Option<String>,
    pub params: Vec<ParamDoc>,
    pub returns: Option<String>,
    #[serde(rename = "async")]
    pub is_async: bool,
}

static FN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:export\s+)?(async\s+)?function\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*\(([^)]*)\)\s*\{")
        .unwrap()
});

static ALIAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*=\s*([A-Za-z_$][A-Za-z0-9_$]*)\s*;")
        .unwrap()
});

static PARAM_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^@param\s+(?:\{([^}]*)\}\s+)?(\[?\w+\]?)(?:(?:\s+[-–—]\s*|\s+)(.+))?\s*$")
        .unwrap()
});

static RETURNS_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^@returns?\s+(?:\{([^}]*)\}\s*)?(.*)").unwrap());

/// Fast single-pass JSDoc + function signature extractor replacing runtime `acorn` AST parsing.
pub fn extract_legacy_help_docs(source: &str) -> Vec<HelperDoc> {
    let mut map: HashMap<String, HelperDoc> = HashMap::new();

    for caps in FN_RE.captures_iter(source) {
        let full = caps.get(0).unwrap();
        let is_async = caps.get(1).is_some();
        let name = caps[2].to_string();
        let raw_params = &caps[3];

        let jsdoc = find_preceding_jsdoc(source, full.start()).map(parse_jsdoc);
        let params = parse_params(raw_params, jsdoc.as_ref());
        let param_sig: Vec<String> = params
            .iter()
            .map(|p| {
                let rest = if p.rest { "..." } else { "" };
                let opt = if p.optional { "?" } else { "" };
                format!("{rest}{}{opt}", p.name)
            })
            .collect();
        let returns = jsdoc
            .as_ref()
            .and_then(|d| d.returns.clone())
            .or_else(|| if is_async { Some("Promise<...>".into()) } else { None });
        let signature = match &returns {
            Some(ret) => format!("{name}({}) → {ret}", param_sig.join(", ")),
            None => format!("{name}({})", param_sig.join(", ")),
        };

        map.insert(
            name.clone(),
            HelperDoc {
                name,
                signature,
                description: jsdoc.and_then(|d| d.description),
                params,
                returns,
                is_async,
            },
        );
    }

    for caps in ALIAS_RE.captures_iter(source) {
        let alias = caps[1].to_string();
        let target = &caps[2];
        if !map.contains_key(&alias) {
            if let Some(mut existing) = map.get(target).cloned() {
                existing.name = alias.clone();
                map.insert(alias, existing);
            }
        }
    }

    map.into_values().collect()
}

struct ParsedJsDoc {
    description: Option<String>,
    params: Vec<(String, Option<String>, Option<String>)>,
    returns: Option<String>,
}

fn find_preceding_jsdoc(source: &str, fn_start: usize) -> Option<&str> {
    let prefix = source[..fn_start].trim_end();
    if !prefix.ends_with("*/") {
        return None;
    }
    let start = prefix.rfind("/**")?;
    Some(&prefix[start + 3..prefix.len() - 2])
}

fn parse_jsdoc(raw: &str) -> ParsedJsDoc {
    let mut desc_lines = Vec::new();
    let mut params = Vec::new();
    let mut returns = None;

    for raw_line in raw.lines() {
        let line = raw_line
            .trim()
            .trim_start_matches('*')
            .trim();
        if let Some(caps) = PARAM_TAG_RE.captures(line) {
            let ty = caps.get(1).map(|m| m.as_str().to_string()).filter(|s| !s.is_empty());
            let name = caps[2].trim_matches(|c| c == '[' || c == ']').to_string();
            let desc = caps.get(3).map(|m| m.as_str().to_string()).filter(|s| !s.is_empty());
            params.push((name, ty, desc));
            continue;
        }
        if let Some(caps) = RETURNS_TAG_RE.captures(line) {
            let ty = caps.get(1).map(|m| m.as_str().to_string()).filter(|s| !s.is_empty());
            let rest = caps.get(2).map(|m| m.as_str().to_string()).filter(|s| !s.is_empty());
            returns = ty.or(rest);
            continue;
        }
        if line.starts_with('@') {
            continue;
        }
        if !line.is_empty() {
            desc_lines.push(line);
        }
    }

    let description = desc_lines.join(" ").trim().to_string();
    ParsedJsDoc {
        description: if description.is_empty() {
            None
        } else {
            Some(description)
        },
        params,
        returns,
    }
}

fn parse_params(raw_params: &str, jsdoc: Option<&ParsedJsDoc>) -> Vec<ParamDoc> {
    if raw_params.trim().is_empty() {
        return Vec::new();
    }
    split_top_level_commas(raw_params)
        .into_iter()
        .map(|part| {
            let trimmed = part.trim();
            let (rest, clean) = if let Some(r) = trimmed.strip_prefix("...") {
                (true, r.trim())
            } else {
                (false, trimmed)
            };
            let (lhs, default) = if let Some((l, r)) = clean.split_once('=') {
                (l.trim(), Some(r.trim().to_string()))
            } else {
                (clean, None)
            };
            let name = if lhs.starts_with('{') {
                let inner = lhs.trim_matches(|c| c == '{' || c == '}');
                let keys: Vec<&str> = inner
                    .split(',')
                    .map(|k| k.split(':').next().unwrap_or("?").trim())
                    .filter(|k| !k.is_empty())
                    .collect();
                format!("{{{}}}", keys.join(", "))
            } else if lhs.starts_with('[') {
                "[...]".into()
            } else {
                lhs.split(':').next().unwrap_or("?").trim().to_string()
            };
            let optional = rest || default.is_some();
            let jsdoc_match = jsdoc.and_then(|d| d.params.iter().find(|p| p.0 == name));
            ParamDoc {
                name,
                ty: jsdoc_match.and_then(|p| p.1.clone()),
                description: jsdoc_match.and_then(|p| p.2.clone()),
                optional,
                rest,
                default,
            }
        })
        .collect()
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&s[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start <= s.len() {
        parts.push(&s[start..]);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_jsdoc_and_aliases_without_ast() {
        let src = r#"
/**
 * Click an element.
 * @param {string} selector Target selector
 * @returns {Promise<void>}
 */
export async function click(selector, opts = {}) {
  return;
}
export const tap = click;
"#;
        let docs = extract_legacy_help_docs(src);
        let click_doc = docs.iter().find(|d| d.name == "click").unwrap();
        assert!(click_doc.is_async);
        assert_eq!(click_doc.description.as_deref(), Some("Click an element."));
        assert_eq!(click_doc.params.len(), 2);
        assert_eq!(click_doc.params[0].ty.as_deref(), Some("string"));
        assert!(click_doc.params[1].optional);
        assert!(docs.iter().any(|d| d.name == "tap"));
    }
}
