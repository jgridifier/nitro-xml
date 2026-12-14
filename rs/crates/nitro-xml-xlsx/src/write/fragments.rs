// SPDX-License-Identifier: MIT
//! Pull direct child elements out of a part as raw XML slices (carry unmodelled markup).

/// Direct children of the first element, as `(local name, raw element xml)`.
pub fn direct_child_xml(xml: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = xml.chars().collect();
    let mut i = 0;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i + 1 < chars.len() && chars[i] == '<' && chars[i + 1] == '?' {
        if let Some(end) = find_seq(&chars, i, &['?', '>']) {
            i = end;
        }
    }
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() || chars[i] != '<' {
        return Vec::new();
    }
    let Some(root_end) = end_of_start_tag(&chars, i) else {
        return Vec::new();
    };
    if chars.get(root_end.saturating_sub(2)) == Some(&'/') {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = root_end;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '<' {
            break;
        }
        if chars.get(i + 1) == Some(&'/') {
            break;
        }
        if chars.get(i + 1) == Some(&'!') {
            if let Some(end) = skip_comment_or_decl(&chars, i) {
                i = end;
                continue;
            }
            break;
        }
        if chars.get(i + 1) == Some(&'?') {
            if let Some(end) = find_seq(&chars, i, &['?', '>']) {
                i = end;
                continue;
            }
            break;
        }
        let start = i;
        let Some(name) = element_local_name(&chars, i) else {
            break;
        };
        let Some(tag_end) = end_of_start_tag(&chars, i) else {
            break;
        };
        let self_closing = tag_end >= 2 && chars[tag_end - 2] == '/';
        let end = if self_closing {
            tag_end
        } else {
            match find_element_end(&chars, tag_end, &name) {
                Some(end) => end,
                None => break,
            }
        };
        let raw: String = chars[start..end].iter().collect();
        out.push((name, raw));
        i = end;
    }
    out
}

fn element_local_name(chars: &[char], lt: usize) -> Option<String> {
    if chars.get(lt) != Some(&'<') {
        return None;
    }
    let mut i = lt + 1;
    let start = i;
    while i < chars.len() && is_name_char(chars[i]) {
        i += 1;
    }
    if i == start {
        return None;
    }
    let token: String = chars[start..i].iter().collect();
    Some(match token.rsplit_once(':') {
        Some((_, local)) => local.to_owned(),
        None => token,
    })
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == ':' || ch == '-' || ch == '.'
}

fn end_of_start_tag(chars: &[char], lt: usize) -> Option<usize> {
    let mut i = lt + 1;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                i += 1;
            }
            '>' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn find_element_end(chars: &[char], mut i: usize, local: &str) -> Option<usize> {
    let mut depth = 1i32;
    while i < chars.len() {
        if chars[i] != '<' {
            i += 1;
            continue;
        }
        if chars.get(i + 1) == Some(&'!') {
            i = skip_comment_or_decl(chars, i).unwrap_or(chars.len());
            continue;
        }
        if chars.get(i + 1) == Some(&'?') {
            i = find_seq(chars, i, &['?', '>']).unwrap_or(chars.len());
            continue;
        }
        if chars.get(i + 1) == Some(&'/') {
            let name = element_local_name_from_close(chars, i)?;
            let end = end_of_start_tag(chars, i)?;
            if name == local {
                depth -= 1;
                if depth == 0 {
                    return Some(end);
                }
            }
            i = end;
            continue;
        }
        let name = element_local_name(chars, i)?;
        let end = end_of_start_tag(chars, i)?;
        let self_closing = end >= 2 && chars[end - 2] == '/';
        if !self_closing && name == local {
            depth += 1;
        }
        i = end;
    }
    None
}

fn element_local_name_from_close(chars: &[char], lt: usize) -> Option<String> {
    if chars.get(lt) != Some(&'<') || chars.get(lt + 1) != Some(&'/') {
        return None;
    }
    let mut i = lt + 2;
    let start = i;
    while i < chars.len() && is_name_char(chars[i]) {
        i += 1;
    }
    if i == start {
        return None;
    }
    let token: String = chars[start..i].iter().collect();
    Some(match token.rsplit_once(':') {
        Some((_, local)) => local.to_owned(),
        None => token,
    })
}

fn skip_comment_or_decl(chars: &[char], i: usize) -> Option<usize> {
    if chars.get(i + 1) == Some(&'!') && chars.get(i + 2) == Some(&'-') {
        return find_seq(chars, i, &['-', '-', '>']);
    }
    end_of_start_tag(chars, i)
}

fn find_seq(chars: &[char], from: usize, seq: &[char]) -> Option<usize> {
    if seq.is_empty() || from >= chars.len() {
        return None;
    }
    let mut i = from;
    while i + seq.len() <= chars.len() {
        if chars[i..i + seq.len()] == *seq {
            return Some(i + seq.len());
        }
        i += 1;
    }
    None
}

/// Namespace attributes for a part's root that is written fresh around carried children.
///
/// `ours` are the `(prefix, uri)` pairs the writer declares (`""` is the default namespace) and
/// `ignorable` the prefixes it marks `mc:Ignorable`. Every `xmlns:p` the source root declares
/// for a prefix not in `ours` is added, so a carried `<x:pageMargins>` or `x14ac:` attribute
/// still resolves, and the source's own `mc:Ignorable` prefixes are kept.
pub fn root_namespaces(source: Option<&str>, ours: &[(&str, &str)], ignorable: &[&str]) -> String {
    let (decls, source_ignorable) = source.map(source_root_namespaces).unwrap_or_default();
    let mut out = String::new();
    let mut declared: Vec<&str> = Vec::new();
    for (prefix, uri) in ours {
        declared.push(prefix);
        if prefix.is_empty() {
            out.push_str(&format!(" xmlns=\"{uri}\""));
        } else {
            out.push_str(&format!(" xmlns:{prefix}=\"{uri}\""));
        }
    }
    for (prefix, uri) in &decls {
        if !declared.contains(&prefix.as_str()) {
            declared.push(prefix);
            out.push_str(&format!(" xmlns:{prefix}=\"{uri}\""));
        }
    }
    let mut marked: Vec<&str> = ignorable.to_vec();
    for prefix in &source_ignorable {
        if declared.contains(&prefix.as_str()) && !marked.contains(&prefix.as_str()) {
            marked.push(prefix);
        }
    }
    if !marked.is_empty() {
        if !declared.contains(&"mc") {
            out.push_str(
                " xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"",
            );
        }
        out.push_str(&format!(" mc:Ignorable=\"{}\"", marked.join(" ")));
    }
    out
}

/// `xmlns:p` declarations (in order) and `mc:Ignorable` prefixes on a part's root element.
fn source_root_namespaces(xml: &str) -> (Vec<(String, String)>, Vec<String>) {
    let chars: Vec<char> = xml.chars().collect();
    let mut i = 0;
    loop {
        while i < chars.len() && chars[i] != '<' {
            i += 1;
        }
        match chars.get(i + 1) {
            Some('?') => match find_seq(&chars, i, &['?', '>']) {
                Some(end) => i = end,
                None => return Default::default(),
            },
            Some('!') => match skip_comment_or_decl(&chars, i) {
                Some(end) => i = end,
                None => return Default::default(),
            },
            Some(_) => break,
            None => return Default::default(),
        }
    }
    let Some(end) = end_of_start_tag(&chars, i) else {
        return Default::default();
    };
    let tag: String = chars[i..end].iter().collect();
    let mut decls = Vec::new();
    let mut ignorable = Vec::new();
    let mut rest = tag.as_str();
    while let Some(eq) = rest.find("=\"") {
        let name = rest[..eq]
            .rsplit(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("");
        let after = &rest[eq + 2..];
        let Some(close) = after.find('"') else { break };
        let value = &after[..close];
        if let Some(prefix) = name.strip_prefix("xmlns:") {
            if !prefix.is_empty() {
                decls.push((prefix.to_owned(), value.to_owned()));
            }
        } else if name.ends_with(":Ignorable") {
            ignorable.extend(value.split_whitespace().map(str::to_owned));
        }
        rest = &after[close + 1..];
    }
    (decls, ignorable)
}

#[cfg(test)]
mod root_namespace_tests {
    use super::root_namespaces;

    #[test]
    fn a_prefixed_source_keeps_its_prefix_declared() {
        // Catches: carried `<x:pageMargins>` written under a root that declares no `x`, so the
        // saved sheet is not well-formed XML and its cells read back as nothing.
        let src = "\u{feff}<?xml version=\"1.0\"?><x:worksheet xmlns:r=\"R\" xmlns:x=\"M\" xmlns:mc=\"MC\" mc:Ignorable=\"x14ac\" xmlns:x14ac=\"AC\"><x:sheetData/></x:worksheet>";
        let attrs = root_namespaces(Some(src), &[("", "M"), ("r", "R")], &[]);
        assert_eq!(
            attrs,
            " xmlns=\"M\" xmlns:r=\"R\" xmlns:x=\"M\" xmlns:mc=\"MC\" xmlns:x14ac=\"AC\" mc:Ignorable=\"x14ac\""
        );
    }

    #[test]
    fn a_plain_source_adds_nothing() {
        // Negative control: a source with only the writer's own declarations changes nothing.
        let src = "<worksheet xmlns=\"M\" xmlns:r=\"R\"><sheetData/></worksheet>";
        assert_eq!(
            root_namespaces(Some(src), &[("", "M"), ("r", "R")], &[]),
            " xmlns=\"M\" xmlns:r=\"R\""
        );
        assert_eq!(
            root_namespaces(None, &[("", "M"), ("mc", "MC")], &["x14ac"]),
            " xmlns=\"M\" xmlns:mc=\"MC\" mc:Ignorable=\"x14ac\""
        );
    }
}
