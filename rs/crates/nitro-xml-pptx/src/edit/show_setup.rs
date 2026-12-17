// SPDX-License-Identifier: MIT
//! Slide Show > Set Up Slide Show (#1443): the show type, looping, timings, animation and the slides to play, as
//! `p:presentationPr/p:showPr` in `ppt/presProps.xml`. Read when the deck opens; written back only when it changed,
//! keeping what the dialog does not show (`p:penClr`, `p:extLst`, a custom show, a kiosk's restart time).

use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};
use serde::{Deserialize, Serialize};

use crate::inheritance::{attr, child_local};

/// How the show is given: `speaker` (full screen, the presenter clicks), `browse` (in a window) or `kiosk` (full
/// screen, loops, advances only by timings and links).
pub const KINDS: [&str; 3] = ["speaker", "browse", "kiosk"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowSetup {
    /// One of [`KINDS`].
    pub kind: String,
    /// `@loop`: start again after the last slide until Esc. A kiosk always loops.
    #[serde(rename = "loop")]
    pub loop_: bool,
    /// `@useTimings`: advance by each slide's saved "After" time.
    pub timings: bool,
    /// `@showAnimation`: play animations (off shows every build finished).
    pub animations: bool,
    /// `@showNarration`: kept as read; the dialog does not show it.
    pub narration: bool,
    /// `p:sldRg`: the first and last slide to show, 1-based. `None` is every slide (or the custom show).
    pub range: Option<(u32, u32)>,
    /// The file names a custom show (`p:custShow`); kept while `range` is unset.
    pub custom: bool,
}

impl Default for ShowSetup {
    fn default() -> Self {
        Self {
            kind: "speaker".to_owned(),
            loop_: false,
            timings: true,
            animations: true,
            narration: false,
            range: None,
            custom: false,
        }
    }
}

impl ShowSetup {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the show starts again after the last slide.
    pub fn loops(&self) -> bool {
        self.loop_ || self.kind == "kiosk"
    }
}

fn flag(el: &Element, name: &str, default: bool) -> bool {
    match attr(el, name) {
        Some("1" | "true") => true,
        Some("0" | "false") => false,
        _ => default,
    }
}

/// The setup a `ppt/presProps.xml` holds; the defaults when it has none or does not parse.
pub fn read(xml: Option<&str>) -> ShowSetup {
    let mut out = ShowSetup::default();
    let Some(doc) = xml.and_then(|x| parse_xml_str(x).ok()) else {
        return out;
    };
    let Some(show) = child_local(&doc.root, "showPr", ns::P) else {
        return out;
    };
    out.loop_ = flag(show, "loop", false);
    out.timings = flag(show, "useTimings", true);
    out.animations = flag(show, "showAnimation", true);
    out.narration = flag(show, "showNarration", false);
    for node in &show.children {
        let Node::Element(el) = node else { continue };
        match el.local.as_str() {
            "browse" => out.kind = "browse".to_owned(),
            "kiosk" => out.kind = "kiosk".to_owned(),
            "sldRg" => {
                let n = |k: &str| attr(el, k).and_then(|v| v.parse::<u32>().ok());
                if let (Some(st), Some(en)) = (n("st"), n("en")) {
                    if st >= 1 && en >= st {
                        out.range = Some((st, en));
                    }
                }
            }
            "custShow" => out.custom = true,
            _ => {}
        }
    }
    out
}

/// `[start, end)` of the first element named `<{prefix}{local}` in `xml[from..to]`, self-closing or not. Elements of
/// that name do not nest in a presProps part.
fn span(xml: &str, prefix: &str, local: &str, from: usize, to: usize) -> Option<(usize, usize)> {
    let open = format!("<{prefix}{local}");
    let mut at = from;
    let start = loop {
        let i = at + xml[at..to].find(&open)?;
        // `<p:showPr` must not match `<p:showPrX`.
        match xml[i + open.len()..].chars().next() {
            Some(c) if c == '>' || c == '/' || c.is_whitespace() => break i,
            _ => at = i + open.len(),
        }
    };
    let tag_end = start + xml[start..to].find('>')? + 1;
    if xml[..tag_end].ends_with("/>") {
        return Some((start, tag_end));
    }
    let close = format!("</{prefix}{local}>");
    let end = tag_end + xml[tag_end..to].find(&close)? + close.len();
    Some((start, end))
}

const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NEW_PART: &str = r#"<p:presentationPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"></p:presentationPr>"#;

/// `xml` (a presProps part, or `None` for a new one) with its `p:showPr` set to `setup`.
pub fn write(xml: Option<&str>, setup: &ShowSetup) -> String {
    let xml = match xml {
        Some(x) => x.to_owned(),
        None => format!("{XML_DECL}\n{NEW_PART}"),
    };
    // The root's prefix (`p:`), from its start tag.
    let Some(root) = xml
        .match_indices('<')
        .map(|(i, _)| i)
        .find(|&i| !matches!(xml[i + 1..].chars().next(), Some('?' | '!')))
    else {
        return xml;
    };
    let name_end = root
        + 1
        + xml[root + 1..]
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(0);
    let name = xml[root + 1..name_end].to_owned();
    let prefix = name
        .rsplit_once(':')
        .map(|(p, _)| format!("{p}:"))
        .unwrap_or_default();
    let Some(root_tag_end) = xml[root..].find('>').map(|i| root + i + 1) else {
        return xml;
    };
    // A self-closing root gets a closing tag first.
    let (xml, root_tag_end) = if xml[..root_tag_end].ends_with("/>") {
        let mut x = xml[..root_tag_end - 2].trim_end().to_owned();
        x.push('>');
        let end = x.len();
        x.push_str(&format!("</{name}>"));
        x.push_str(&xml[root_tag_end..]);
        (x, end)
    } else {
        (xml, root_tag_end)
    };
    let root_close = xml.rfind(&format!("</{name}>")).unwrap_or(xml.len());
    let old = span(&xml, &prefix, "showPr", root_tag_end, root_close);
    let keep = |local: &str| -> Option<String> {
        let (s, e) = old?;
        span(&xml, &prefix, local, s, e).map(|(a, b)| xml[a..b].to_owned())
    };
    let mut el = format!("<{prefix}showPr");
    if setup.loop_ {
        el.push_str(r#" loop="1""#);
    }
    if setup.narration {
        el.push_str(r#" showNarration="1""#);
    }
    if !setup.animations {
        el.push_str(r#" showAnimation="0""#);
    }
    if !setup.timings {
        el.push_str(r#" useTimings="0""#);
    }
    el.push('>');
    match setup.kind.as_str() {
        "browse" => el.push_str(&keep("browse").unwrap_or_else(|| format!("<{prefix}browse/>"))),
        "kiosk" => el.push_str(&keep("kiosk").unwrap_or_else(|| format!("<{prefix}kiosk/>"))),
        _ => el.push_str(&format!("<{prefix}present/>")),
    }
    match (
        setup.range,
        setup.custom.then(|| keep("custShow")).flatten(),
    ) {
        (Some((st, en)), _) => el.push_str(&format!(r#"<{prefix}sldRg st="{st}" en="{en}"/>"#)),
        (None, Some(custom)) => el.push_str(&custom),
        (None, None) => el.push_str(&format!("<{prefix}sldAll/>")),
    }
    for local in ["penClr", "extLst"] {
        if let Some(part) = keep(local) {
            el.push_str(&part);
        }
    }
    el.push_str(&format!("</{prefix}showPr>"));
    match old {
        Some((s, e)) => format!("{}{el}{}", &xml[..s], &xml[e..]),
        None => {
            // CT_PresentationProperties: htmlPubPr, webPr, prnPr, showPr, clrMru, extLst.
            let at = ["clrMru", "extLst"]
                .iter()
                .filter_map(|l| span(&xml, &prefix, l, root_tag_end, root_close).map(|(s, _)| s))
                .min()
                .unwrap_or(root_close);
            format!("{}{el}{}", &xml[..at], &xml[at..])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROPS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentationPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:showPr showNarration="1"><p:kiosk restart="60000"/><p:sldAll/><p:penClr><a:prstClr val="red"/></p:penClr><p:extLst><p:ext uri="{EC167BDD-8182-4AB7-AECC-EB403E3ABB37}"/></p:extLst></p:showPr><p:clrMru><a:srgbClr val="FF0000"/></p:clrMru><p:extLst><p:ext uri="{E76CE94A-603C-4142-B9EB-6D1370010A27}"/></p:extLst></p:presentationPr>"#;

    #[test]
    fn catches_show_setup_losing_what_the_dialog_does_not_show() {
        // Catches: a kiosk's restart time, the pen colour, the showPr extension list or the deck's colour history
        // dropped when the setup is written, `p:showPr` written after `p:clrMru` (PowerPoint repairs the file), or a
        // setup that does not read back as written.
        let read_back = read(Some(PROPS));
        assert_eq!(read_back.kind, "kiosk");
        assert!(read_back.narration && read_back.timings && read_back.animations);
        let mut next = read_back.clone();
        next.timings = false;
        next.range = Some((2, 4));
        let xml = write(Some(PROPS), &next);
        assert!(xml.contains(r#"<p:showPr showNarration="1" useTimings="0"><p:kiosk restart="60000"/><p:sldRg st="2" en="4"/><p:penClr><a:prstClr val="red"/></p:penClr><p:extLst><p:ext uri="{EC167BDD-8182-4AB7-AECC-EB403E3ABB37}"/></p:extLst></p:showPr><p:clrMru>"#), "{xml}");
        assert!(xml.contains("{E76CE94A-603C-4142-B9EB-6D1370010A27}"));
        assert_eq!(read(Some(&xml)), next);
        assert!(parse_xml_str(&xml).is_ok());
    }

    #[test]
    fn catches_show_setup_missing_from_a_bare_or_absent_part() {
        // Catches: no `p:showPr` written into a presProps that has none (or none at all), or it landed after the
        // root's own extension list.
        let setup = ShowSetup {
            loop_: true,
            ..ShowSetup::default()
        };
        let bare = r#"<p:presentationPr xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:extLst/></p:presentationPr>"#;
        let xml = write(Some(bare), &setup);
        assert!(
            xml.contains(r#"<p:showPr loop="1"><p:present/><p:sldAll/></p:showPr><p:extLst/>"#),
            "{xml}"
        );
        let fresh = write(None, &setup);
        assert_eq!(read(Some(&fresh)), setup);
        let closed = r#"<p:presentationPr xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#;
        assert_eq!(read(Some(&write(Some(closed), &setup))), setup);
    }
}
