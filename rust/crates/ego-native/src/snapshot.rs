use std::collections::HashMap;

#[derive(Debug, Clone)]
struct TreeNode<'a> {
    text: &'a str,
    children: Vec<TreeNode<'a>>,
}

/// Removes redundant unnamed containers and invisible text nodes in a single pass,
/// preserving line endings, trailing newline, semantic wrappers, refs, and quotes.
pub fn compact_snapshot_content(content: &str) -> String {
    if content.is_empty() {
        return String::new();
    }
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_newline = content.ends_with(newline);

    let lines: Vec<&str> = content
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.trim().is_empty())
        .collect();

    let Some(root_idx) = lines.iter().position(|l| l.trim() == "root") else {
        return content.to_string();
    };

    let mut roots: Vec<TreeNode<'_>> = Vec::new();
    let mut stack: Vec<(usize, TreeNode<'_>)> = Vec::with_capacity(32);

    for &line in &lines[root_idx..] {
        let trimmed_start = line.trim_start();
        let indent = line.len() - trimmed_start.len();
        if indent % 2 != 0 {
            return content.to_string();
        }
        let node = TreeNode {
            text: line.trim(),
            children: Vec::new(),
        };
        while let Some((top_indent, _)) = stack.last() {
            if *top_indent >= indent {
                let (_, finished) = stack.pop().unwrap();
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(finished);
                } else {
                    roots.push(finished);
                }
            } else {
                break;
            }
        }
        stack.push((indent, node));
    }

    while let Some((_, finished)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(finished);
        } else {
            roots.push(finished);
        }
    }

    enum OutNode {
        Owned { text: String, children: Vec<OutNode> },
    }

    fn compact_node(node: TreeNode<'_>) -> Vec<OutNode> {
        let text = omit_unusable_locator_status(node.text);
        let children: Vec<OutNode> = node.children.into_iter().flat_map(compact_node).collect();
        if is_empty_snapshot_text(&text) {
            return Vec::new();
        }
        if text == "container" && children.is_empty() {
            return Vec::new();
        }
        if text == "container" && children.len() == 1 {
            return children;
        }
        vec![OutNode::Owned { text, children }]
    }

    fn render(nodes: &[OutNode], depth: usize, newline: &str, out: &mut String, first: &mut bool) {
        for OutNode::Owned { text, children } in nodes {
            if !*first {
                out.push_str(newline);
            }
            *first = false;
            for _ in 0..depth {
                out.push_str("  ");
            }
            out.push_str(text);
            render(children, depth + 1, newline, out, first);
        }
    }

    let compacted: Vec<OutNode> = roots.into_iter().flat_map(compact_node).collect();
    let mut out = String::with_capacity(content.len());
    let mut first = true;
    for &header in &lines[..root_idx] {
        if !first {
            out.push_str(newline);
        }
        first = false;
        out.push_str(header);
    }
    render(&compacted, 0, newline, &mut out, &mut first);
    if trailing_newline && !out.is_empty() {
        out.push_str(newline);
    }
    out
}

/// Quote-aware single-pass `[ref=<old>` metadata rewriting.
pub fn rewrite_snapshot_ref_ids(content: &str, pairs: &[(String, String)]) -> String {
    if content.is_empty() || pairs.is_empty() {
        return content.to_string();
    }
    let map: HashMap<&str, &str> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let mut out = String::with_capacity(content.len() + 64);
    let mut pos = 0usize;
    let bytes = content.as_bytes();
    while pos <= bytes.len() {
        let line_end = content[pos..]
            .find(|c| c == '\n' || c == '\r')
            .map(|i| pos + i)
            .unwrap_or(bytes.len());
        let line = &content[pos..line_end];

        if !line.is_empty() {
            if let Some(meta_start) = find_snapshot_metadata_start(line) {
                let meta = &line[meta_start..];
                if let Some(after_prefix) = meta.strip_prefix("[ref=") {
                    let id_len = after_prefix
                        .find(|c| c == ',' || c == ']')
                        .unwrap_or(after_prefix.len());
                    let ref_id = &after_prefix[..id_len];
                    if let Some(&new_id) = map.get(ref_id) {
                        out.push_str(&line[..meta_start]);
                        out.push_str("[ref=");
                        out.push_str(new_id);
                        out.push_str(&after_prefix[id_len..]);
                    } else {
                        out.push_str(line);
                    }
                } else {
                    out.push_str(line);
                }
            } else {
                out.push_str(line);
            }
        }

        if line_end == bytes.len() {
            break;
        }
        let mut sep_end = line_end + 1;
        if bytes[line_end] == b'\r' && bytes.get(sep_end) == Some(&b'\n') {
            sep_end += 1;
        }
        out.push_str(&content[line_end..sep_end]);
        pos = sep_end;
        if pos == bytes.len() {
            break;
        }
    }
    out
}

/// Scans an indented snapshot for `[ref=...]` tokens inside `iframe` -> `root` subtrees.
pub fn iframe_descendant_ref_ids(content: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let mut iframe_indent: Option<usize> = None;
    let mut frame_root_indent: Option<usize> = None;

    for raw_line in content.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let starts_iframe = text == "iframe" || text.starts_with("iframe ");

        if iframe_indent.is_none() {
            if starts_iframe {
                iframe_indent = Some(indent);
            }
            continue;
        }

        if let Some(ifr_indent) = iframe_indent {
            if frame_root_indent.is_none() {
                if (text == "root" || text.starts_with("root ")) && indent >= ifr_indent {
                    frame_root_indent = Some(indent);
                } else if indent <= ifr_indent {
                    iframe_indent = if starts_iframe { Some(indent) } else { None };
                }
                continue;
            }
        }

        if let Some(root_indent) = frame_root_indent {
            if indent <= root_indent {
                iframe_indent = if starts_iframe { Some(indent) } else { None };
                frame_root_indent = None;
                continue;
            }
            if let Some(meta_start) = find_snapshot_metadata_start(line) {
                if let Some(after) = line[meta_start..].strip_prefix("[ref=") {
                    let id_len = after.find(|c| c == ',' || c == ']').unwrap_or(after.len());
                    if id_len > 0 {
                        refs.push(after[..id_len].to_string());
                    }
                }
            }
        }
    }

    refs
}

fn find_snapshot_metadata_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quoted = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && b == b'\\' {
            escaped = true;
            continue;
        }
        if b == b'"' {
            quoted = !quoted;
            continue;
        }
        if !quoted && text[idx..].starts_with("[ref=") {
            if idx == 0 || text[..idx].chars().next_back().map_or(false, char::is_whitespace) {
                return Some(idx);
            }
        }
    }
    None
}

fn omit_unusable_locator_status(text: &str) -> String {
    let Some(meta_start) = find_snapshot_metadata_start(text) else {
        return text.to_string();
    };
    let meta = &text[meta_start..];
    if !meta.ends_with(']') {
        return text.to_string();
    }
    if let Some(comma) = meta.find(',') {
        let after_comma = &meta[comma + 1..];
        let trimmed_after = after_comma.trim_start();
        for status in ["loc=unstable", "loc=ambiguous"] {
            if let Some(rest) = trimmed_after.strip_prefix(status) {
                if rest.starts_with(',') || rest.starts_with(']') {
                    let mut out = String::with_capacity(text.len());
                    out.push_str(&text[..meta_start]);
                    out.push_str(&meta[..comma]);
                    out.push_str(rest);
                    return out;
                }
            }
        }
    }
    text.to_string()
}

fn is_empty_snapshot_text(text: &str) -> bool {
    if text == "text" {
        return true;
    }
    let Some(rest) = text.strip_prefix("text") else {
        return false;
    };
    let trimmed = rest.trim_start();
    if trimmed.len() == rest.len() || !trimmed.starts_with('"') || !trimmed.ends_with('"') {
        return false;
    }
    let Ok(parsed) = serde_json::from_str::<String>(trimmed) else {
        return false;
    };
    parsed.chars().all(is_blank_or_format_char)
}

fn is_blank_or_format_char(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '\u{00AD}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061C}'
                | '\u{06DD}'
                | '\u{070F}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08E2}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compacts_containers_and_unstable_locators_with_exact_parity() {
        let content = [
            "root",
            "  container",
            "  container",
            "    container",
            "      button [ref=1, loc=unstable]",
            "        text \"Save\"",
            "  container",
            "    text \"A\"",
            "    text \"B\"",
            "  text",
            "  text \"\u{00A0}\"",
            "  text \"\u{200B}\"",
            "  container \"Section\"",
            "    text \"Title\"",
            "  container [ref=2, loc=ambiguous]",
            "  button [ref=3, loc=css:#confirm]",
            "  button [ref=5, loc=css:[loc=unstable]]",
            "  anchor [ref=6, loc=unstable, url=https://example.com/item]",
            "  text \"literal [ref=9, loc=unstable]\"",
            "  image",
            "  svg_root",
            "  canvas",
            "  iframe [ref=4, loc=unstable]",
            "    root",
            "  list",
            "    list_item",
            "  table",
            "    table_row",
            "      table_cell",
        ]
        .join("\n");

        let expected = [
            "root",
            "  button [ref=1]",
            "    text \"Save\"",
            "  container",
            "    text \"A\"",
            "    text \"B\"",
            "  container \"Section\"",
            "    text \"Title\"",
            "  container [ref=2]",
            "  button [ref=3, loc=css:#confirm]",
            "  button [ref=5, loc=css:[loc=unstable]]",
            "  anchor [ref=6, url=https://example.com/item]",
            "  text \"literal [ref=9, loc=unstable]\"",
            "  image",
            "  svg_root",
            "  canvas",
            "  iframe [ref=4]",
            "    root",
            "  list",
            "    list_item",
            "  table",
            "    table_row",
            "      table_cell",
        ]
        .join("\n");

        assert_eq!(compact_snapshot_content(&content), expected);
        assert_eq!(compact_snapshot_content(&expected), expected);
    }

    #[test]
    fn rewrites_ref_ids_without_touching_quotes_or_crlf() {
        let input = [
            "button \"literal \\\"[ref=1]\\\"\" [ref=1, loc=css:[data-ref=\"[ref=1]\"]]",
            "  button \"Second\" [ref=2]",
            "  text \"keep [ref=1]\"",
            "button [ref=99]",
            "",
        ]
        .join("\r\n");

        let expected = [
            "button \"literal \\\"[ref=1]\\\"\" [ref=2, loc=css:[data-ref=\"[ref=1]\"]]",
            "  button \"Second\" [ref=3]",
            "  text \"keep [ref=1]\"",
            "button [ref=99]",
            "",
        ]
        .join("\r\n");

        let pairs = vec![("1".into(), "2".into()), ("2".into(), "3".into())];
        assert_eq!(rewrite_snapshot_ref_ids(&input, &pairs), expected);
    }

    #[test]
    fn extracts_only_iframe_descendant_refs() {
        let content = [
            "root",
            "  button \"Top\" [ref=1]",
            "  iframe [ref=2]",
            "    root",
            "      button \"Inside\" [ref=3]",
            "      textbox \"Input\" [ref=4]",
            "  button \"After\" [ref=5]",
        ]
        .join("\n");
        assert_eq!(iframe_descendant_ref_ids(&content), vec!["3", "4"]);
    }
}
