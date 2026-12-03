// SPDX-License-Identifier: MIT
//! Insert, edit and remove hyperlinks (#558).
//!
//! A link lives on the run model as `link: { href | anchor, tooltip? }` (the same shape the
//! parser reads). The writer maps each `href` to a `TargetMode="External"` relationship at save time;
//! undo restores the blocks, so the link and its relationship disappear together. Only http, https and mailto addresses are accepted.

use std::any::Any;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use super::host::DocxHost;

/// Character style Word applies to link text (blue, underlined).
pub const HYPERLINK_STYLE: &str = "Hyperlink";

const MAX_HREF_LEN: usize = 2048;

fn err(message: impl Into<String>) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

/// Normalise a link address. Accepts only `http:`, `https:` and `mailto:` with no whitespace or
/// control characters, so `javascript:` / `data:` / `file:` targets never reach the package.
pub fn validate_href(raw: &str) -> Result<String, EditError> {
    let href = raw.trim();
    if href.is_empty() {
        return Err(err("link address is empty"));
    }
    if href.len() > MAX_HREF_LEN {
        return Err(err("link address is too long"));
    }
    if href.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(err(
            "link address contains whitespace or control characters",
        ));
    }
    let lower = href.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("mailto:") {
        r
    } else {
        return Err(err(
            "link address must start with http://, https:// or mailto:",
        ));
    };
    if rest.is_empty() || rest.starts_with('/') {
        return Err(err("link address has no host or recipient"));
    }
    Ok(href.to_owned())
}

fn valid_bookmark(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn run_text(run: &Value) -> Option<&str> {
    run.get("text").and_then(|t| t.as_str())
}

fn is_link_style(run: &Value) -> bool {
    run.get("style").and_then(|s| s.as_str()) == Some(HYPERLINK_STYLE)
}

/// Split text runs so `[start, end)` (byte offsets into the paragraph text) is covered by whole
/// runs; returns the indices of the runs inside the range.
fn isolate_range(runs: &mut Vec<Value>, start: usize, end: usize) -> Result<Vec<usize>, EditError> {
    // Remember which run each piece came from so the writer reuses that run's XML properties.
    for (i, run) in runs.iter_mut().enumerate() {
        if let Some(obj) = run.as_object_mut() {
            obj.entry("srcRun").or_insert(json!(i));
        }
    }
    let mut out: Vec<Value> = Vec::with_capacity(runs.len() + 2);
    let mut inside = Vec::new();
    let mut pos = 0usize;
    for run in runs.drain(..) {
        let Some(t) = run_text(&run).map(str::to_owned) else {
            out.push(run);
            continue;
        };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        let cuts: Vec<usize> = [start, end]
            .into_iter()
            .filter(|&c| c > rs && c < re)
            .collect();
        if cuts.is_empty() {
            if rs >= start && re <= end && !t.is_empty() {
                inside.push(out.len());
            }
            out.push(run);
            continue;
        }
        let mut bounds = vec![rs];
        bounds.extend(cuts.iter().copied());
        bounds.push(re);
        for w in bounds.windows(2) {
            let (a, b) = (w[0], w[1]);
            if !t.is_char_boundary(a - rs) || !t.is_char_boundary(b - rs) {
                return Err(err("link range is not on a character boundary"));
            }
            let mut piece = run.clone();
            piece["text"] = json!(&t[a - rs..b - rs]);
            if a >= start && b <= end {
                inside.push(out.len());
            }
            out.push(piece);
        }
    }
    *runs = out;
    Ok(inside)
}

fn paragraph_len(runs: &[Value]) -> usize {
    runs.iter().filter_map(run_text).map(str::len).sum()
}

/// Make `block` a bookmark target and return its bookmark name.
pub fn ensure_heading_bookmark(host: &mut DocxHost, block: usize) -> Result<String, EditError> {
    let para = host.paragraph_mut(block).map_err(err)?;
    if let Some(first) = para
        .get("bookmarks")
        .and_then(|b| b.as_array())
        .and_then(|b| {
            b.iter()
                .filter_map(|n| n.as_str())
                .find(|n| valid_bookmark(n))
        })
    {
        return Ok(first.to_owned());
    }
    let id = para
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("p")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>();
    let name = format!("_nitro_h{block}_{id}");
    let name: String = name.chars().take(40).collect();
    let list = para
        .as_object_mut()
        .ok_or_else(|| err("paragraph is not an object"))?
        .entry("bookmarks")
        .or_insert_with(|| json!([]));
    list.as_array_mut()
        .ok_or_else(|| err("bookmarks is not an array"))?
        .push(json!(name));
    host.mark_touched(block);
    Ok(name)
}

/// Turn `[start, end)` of paragraph `block` into a link, or clear links there when `link` is `None`.
/// With `link == None` and an empty range, the whole link span around `start` is cleared.
pub fn set_link(
    host: &mut DocxHost,
    block: usize,
    start: usize,
    end: usize,
    link: Option<Value>,
) -> Result<(), EditError> {
    let (start, end) = if start == end && link.is_none() {
        link_span(host, block, start)?
    } else {
        (start, end)
    };
    let para = host.paragraph_mut(block).map_err(err)?;
    let runs = para
        .get_mut("runs")
        .and_then(|r| r.as_array_mut())
        .ok_or_else(|| err("paragraph has no runs"))?;
    if start >= end {
        return Err(err("select some text to link"));
    }
    if end > paragraph_len(runs) {
        return Err(err("link range is past the end of the paragraph"));
    }
    let inside = isolate_range(runs, start, end)?;
    if inside.is_empty() {
        return Err(err("selection has no text to link"));
    }
    for i in inside {
        let Some(obj) = runs[i].as_object_mut() else {
            continue;
        };
        match &link {
            Some(l) => {
                obj.insert("link".into(), l.clone());
                obj.insert("style".into(), json!(HYPERLINK_STYLE));
            }
            None => {
                obj.remove("link");
                if obj.get("style").and_then(|s| s.as_str()) == Some(HYPERLINK_STYLE) {
                    obj.remove("style");
                }
            }
        }
    }
    host.mark_touched(block);
    Ok(())
}

/// Link for the `setLink` command args: `href` (validated) or `headingBlock` (bookmark target).
pub fn link_from_args(host: &mut DocxHost, args: &Value) -> Result<Value, EditError> {
    let tooltip = args
        .get("tooltip")
        .and_then(|t| t.as_str())
        .filter(|t| !t.is_empty());
    let mut link = if let Some(href) = args.get("href").and_then(|h| h.as_str()) {
        json!({ "href": validate_href(href)? })
    } else if let Some(hb) = args.get("headingBlock").and_then(|v| v.as_u64()) {
        json!({ "anchor": ensure_heading_bookmark(host, hb as usize)? })
    } else {
        return Err(err("setLink needs href or headingBlock"));
    };
    if let Some(t) = tooltip {
        link["tooltip"] = json!(t);
    }
    Ok(link)
}

fn usize_arg(args: &Value, key: &str) -> Result<usize, EditError> {
    args.get(key)
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .ok_or_else(|| err(format!("missing {key}")))
}

fn host_mut(host: &mut dyn Any) -> Result<&mut DocxHost, EditError> {
    host.downcast_mut::<DocxHost>()
        .ok_or_else(|| err("expected DocxHost"))
}

fn change(label: String) -> ChangeSet {
    let mut cs = ChangeSet::new(ChangeKind::Format, label);
    cs.dirty_parts = vec!["word/document.xml".into()];
    cs
}

pub fn register_link_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setLink", "setLink").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = usize_arg(args, "blockIndex")?;
            let link = link_from_args(h, args)?;
            let (start, end) = (usize_arg(args, "start")?, usize_arg(args, "end")?);
            set_link(h, bi, start, end, Some(link))?;
            Ok(change(format!("setLink {bi}")))
        }),
    );
    registry.register(
        Command::stub("removeLink", "removeLink").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = usize_arg(args, "blockIndex")?;
            let start = usize_arg(args, "start")?;
            let end = args
                .get("end")
                .and_then(|v| v.as_u64())
                .map_or(start, |n| n as usize);
            set_link(h, bi, start, end, None)?;
            Ok(change(format!("removeLink {bi}")))
        }),
    );
    registry.register(
        Command::stub("editLink", "editLink").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = usize_arg(args, "blockIndex")?;
            let at = usize_arg(args, "start")?;
            let link = link_from_args(h, args)?;
            let (s, e) = link_span(h, bi, at)?;
            set_link(h, bi, s, e, Some(link))?;
            Ok(change(format!("editLink {bi}")))
        }),
    );
}

/// Byte range of the link span containing offset `at`.
pub fn link_span(host: &DocxHost, block: usize, at: usize) -> Result<(usize, usize), EditError> {
    let runs = host
        .paragraph(block)
        .map_err(err)?
        .get("runs")
        .and_then(|r| r.as_array())
        .ok_or_else(|| err("paragraph has no runs"))?;
    let mut pos = 0usize;
    let mut span: Option<(usize, usize, Value)> = None;
    for run in runs {
        let len = run_text(run).map(str::len).unwrap_or(0);
        let (rs, re) = (pos, pos + len);
        pos = re;
        if len == 0 {
            continue;
        }
        let link = run.get("link");
        let same = |l: &Value, s: &Option<(usize, usize, Value)>| {
            s.as_ref()
                .is_some_and(|(_, e, sl)| *e == rs && same_target(sl, l))
        };
        match link {
            Some(l) if same(l, &span) => {
                if let Some(s) = span.as_mut() {
                    s.1 = re;
                }
            }
            Some(l) => {
                if span.as_ref().is_some_and(|(s, e, _)| at >= *s && at <= *e) {
                    break;
                }
                span = Some((rs, re, l.clone()));
            }
            None => {
                if span.as_ref().is_some_and(|(s, e, _)| at >= *s && at <= *e) {
                    break;
                }
                span = None;
            }
        }
    }
    span.filter(|(s, e, _)| at >= *s && at <= *e)
        .map(|(s, e, _)| (s, e))
        .ok_or_else(|| err("no link at the caret"))
}

fn same_target(a: &Value, b: &Value) -> bool {
    a.get("href") == b.get("href") && a.get("anchor") == b.get("anchor")
}

/// The link under byte offset `at`: `{ start, end, href?, anchor?, text }`.
pub fn link_at(host: &DocxHost, block: usize, at: usize) -> Option<Value> {
    let (s, e) = link_span(host, block, at).ok()?;
    let runs = host.paragraph(block).ok()?.get("runs")?.as_array()?;
    let mut pos = 0usize;
    let mut text = String::new();
    let mut link = None;
    for run in runs {
        let t = run_text(run).unwrap_or("");
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        if rs >= s && re <= e && !t.is_empty() {
            text.push_str(t);
            link.get_or_insert_with(|| run.get("link").cloned())
                .as_ref()?;
        }
    }
    let link = link??;
    let mut out = json!({ "start": s, "end": e, "text": text });
    for key in ["href", "anchor", "tooltip"] {
        if let Some(v) = link.get(key) {
            out[key] = v.clone();
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> DocxHost {
        DocxHost::stub(vec![json!({
            "type": "paragraph", "id": "p0",
            "runs": [{ "text": "Hello world, again" }],
        })])
    }

    #[test]
    fn catches_script_and_data_urls_reaching_the_package() {
        // Catches: javascript:/data:/file: hrefs (or whitespace-smuggled ones) saved as hyperlink targets.
        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "https://a b",
            "ftp://x",
            "https://",
            "",
            "//evil",
        ] {
            assert!(validate_href(bad).is_err(), "{bad}");
        }
        assert_eq!(validate_href(" https://a.io/x ").unwrap(), "https://a.io/x");
        assert!(validate_href("mailto:a@b.co").is_ok());
    }

    #[test]
    fn catches_link_range_splitting_the_wrong_runs() {
        // Catches: Insert link styling the whole run (or the wrong slice) instead of the selected text.
        let mut h = host();
        set_link(&mut h, 0, 6, 11, Some(json!({"href": "https://a.io"}))).unwrap();
        let runs = h.blocks[0]["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[1]["text"], "world");
        assert_eq!(runs[1]["link"]["href"], "https://a.io");
        assert!(runs[0].get("link").is_none() && runs[2].get("link").is_none());
        assert_eq!(runs[1]["style"], HYPERLINK_STYLE);
    }

    #[test]
    fn catches_remove_link_leaving_style_or_partial_span() {
        // Catches: Remove link clearing only the run under the caret, or leaving the blue underline style.
        let mut h = host();
        set_link(&mut h, 0, 0, 11, Some(json!({"href": "https://a.io"}))).unwrap();
        set_link(&mut h, 0, 3, 3, None).unwrap();
        for r in h.blocks[0]["runs"].as_array().unwrap() {
            assert!(r.get("link").is_none() && r.get("style").is_none(), "{r}");
        }
    }

    #[test]
    fn catches_link_at_missing_the_span_bounds() {
        // Catches: the hover card / Ctrl+K edit seeing a truncated span or a link next door.
        let mut h = host();
        set_link(&mut h, 0, 6, 11, Some(json!({"href": "https://a.io"}))).unwrap();
        let l = link_at(&h, 0, 8).unwrap();
        assert_eq!(
            (l["start"].as_u64(), l["end"].as_u64()),
            (Some(6), Some(11))
        );
        assert_eq!(l["text"], "world");
        assert!(link_at(&h, 0, 2).is_none());
        assert!(link_at(&h, 0, 14).is_none());
    }

    #[test]
    fn catches_heading_link_without_a_bookmark_target() {
        // Catches: a heading link whose anchor names a bookmark that no paragraph carries.
        let mut h = host();
        let n = ensure_heading_bookmark(&mut h, 0).unwrap();
        assert_eq!(h.blocks[0]["bookmarks"][0], n);
        assert_eq!(ensure_heading_bookmark(&mut h, 0).unwrap(), n);
    }
}
