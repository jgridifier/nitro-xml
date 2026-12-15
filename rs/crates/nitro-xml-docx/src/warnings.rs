// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/parse-warnings.ts and parse.ts warning
// assembly; changes listed in PROVENANCE.md.

use std::collections::HashSet;

use nitro_xml_opc::xml::{ns, Document, Element, Node};

use crate::breaks::{has_special_break, is_modeled_break};
use crate::xml_util::{children_w, get_w, text_content};

/// One pass over the document tree: which `w:` element names occur, plus the
/// few elements the warnings inspect. Each separate whole-tree search used to
/// walk the document again, which was a fifth of the time on long documents.
pub struct WordScan<'a> {
    names: HashSet<&'a str>,
    instr_text: Vec<&'a Element>,
    br: Vec<&'a Element>,
    cr: Vec<&'a Element>,
}

impl<'a> WordScan<'a> {
    pub fn of(root: &'a Element) -> Self {
        let mut scan = WordScan {
            names: HashSet::new(),
            instr_text: Vec::new(),
            br: Vec::new(),
            cr: Vec::new(),
        };
        let mut stack = vec![root];
        while let Some(el) = stack.pop() {
            if el.ns.as_deref() == Some(ns::W) {
                let local = el.local.as_str();
                match local {
                    "instrText" => scan.instr_text.push(el),
                    "br" => scan.br.push(el),
                    "cr" => scan.cr.push(el),
                    _ => {}
                }
                scan.names.insert(local);
            }
            // Push in reverse so elements are visited in document order.
            for node in el.children.iter().rev() {
                if let Node::Element(child) = node {
                    stack.push(child);
                }
            }
        }
        scan
    }

    pub fn has(&self, local: &str) -> bool {
        self.names.contains(local)
    }
}

pub fn warnings_for(document: &Document) -> Vec<String> {
    warnings_from(&WordScan::of(&document.root))
}

pub fn warnings_from(scan: &WordScan<'_>) -> Vec<String> {
    let mut warnings = Vec::new();
    let features: [(&[&str], &str); 7] = [
        (
            &["object"],
            "Embedded OLE objects (w:object) are preserved but rendered as a placeholder.",
        ),
        (
            &["altChunk"],
            "Embedded alternate-format content is not represented in the document model.",
        ),
        (
            &["fldSimple", "instrText", "fldChar"],
            "Fields show the result Word last saved while editing; Print Layout recalculates PAGE, NUMPAGES, SECTIONPAGES, DATE and TIME, and tables of contents update from the References tab.",
        ),
        (
            &["moveFrom", "moveTo"],
            "Moved text is linked by its move name: accepting or rejecting either side resolves both. Moves are shown and saved with their range markers.",
        ),
        (
            &["rPrChange"],
            "Formatting-change revisions retain their prior run-properties snapshots and support acceptance and rejection; recording new formatting changes and showing prior formatting in Original display are not supported yet.",
        ),
        (
            &["pPrChange"],
            "Paragraph-formatting-change revisions retain their prior properties snapshots and support acceptance and rejection; recording new paragraph formatting changes and showing prior formatting in Original display are not supported yet.",
        ),
        (
            &["tblPrChange", "trPrChange", "tcPrChange"],
            "Table-structure tracked changes are preserved in the source XML but are not represented in the document model.",
        ),
    ];
    for (names, message) in features {
        if names.iter().any(|name| scan.has(name)) {
            warnings.push(message.to_string());
        }
    }
    for el in scan.instr_text.iter().copied() {
        if text_content(el).to_uppercase().contains("HYPERLINK") {
            warnings.push(
                "Complex HYPERLINK field codes (w:fldChar/w:instrText) are preserved but not parsed as links; their result text edits as plain text.".to_string(),
            );
            break;
        }
    }
    let special_break = scan
        .br
        .iter()
        .any(|br| has_special_break(br) && !is_modeled_break(br))
        || scan.cr.iter().any(|cr| !cr.attrs.is_empty());
    if special_break {
        warnings.push(
            "Some non-line breaks other than page and column breaks are not distinguished from line breaks in the document model; edits to paragraphs containing them are rejected to preserve the original XML.".to_string(),
        );
    }
    warnings
}

pub fn for_each_paragraph(blocks: &[serde_json::Value], visit: &mut dyn FnMut(&serde_json::Value)) {
    for block in blocks {
        if block.get("type").and_then(|v| v.as_str()) == Some("paragraph") {
            visit(block);
        } else if let Some(rows) = block.get("rows").and_then(|v| v.as_array()) {
            for row in rows {
                if let Some(cells) = row.as_array() {
                    for cell in cells {
                        if let Some(paragraphs) = cell.get("paragraphs").and_then(|v| v.as_array())
                        {
                            for p in paragraphs {
                                visit(p);
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn diagram_warnings(groups: &[&[serde_json::Value]]) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut cached = 0usize;
    let mut problems = 0usize;
    for blocks in groups {
        for_each_paragraph(blocks, &mut |paragraph| {
            if let Some(runs) = paragraph.get("runs").and_then(|v| v.as_array()) {
                for run in runs {
                    if let Some(diagram) = run.get("image").and_then(|i| i.get("diagram")) {
                        if diagram.get("rendering").and_then(|v| v.as_str())
                            == Some("cached-drawing")
                        {
                            cached += 1;
                        }
                        if let Some(issues) = diagram.get("issues").and_then(|v| v.as_array()) {
                            problems += issues.len();
                        }
                    }
                }
            }
        });
    }
    if cached > 0 {
        warnings.push(format!(
            "{} SmartArt diagram{} can be drawn from the layout cached in the file; Word layout is not recomputed, so they can differ from Word after edits elsewhere, and their content is not editable. The diagram parts are preserved unchanged on save.",
            cached,
            if cached == 1 { "" } else { "s" }
        ));
    }
    if problems > 0 {
        warnings.push(format!(
            "{} problem{} found reading SmartArt parts (see each diagram's issues).",
            problems,
            if problems == 1 { "" } else { "s" }
        ));
    }
    warnings
}

pub fn image_and_bookmark_warnings(blocks: &[serde_json::Value]) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut has_picture = false;
    let mut has_anchored = false;
    let mut unsupported_kinds: Vec<String> = Vec::new();
    let mut unsupported_seen = std::collections::HashSet::new();
    let mut has_bookmarks = false;
    for_each_paragraph(blocks, &mut |paragraph| {
        if paragraph.get("bookmarks").is_some() {
            has_bookmarks = true;
        }
        if let Some(runs) = paragraph.get("runs").and_then(|v| v.as_array()) {
            for run in runs {
                if let Some(image) = run.get("image") {
                    if let Some(u) = image.get("unsupported").and_then(|v| v.as_str()) {
                        let diagram_rendering = image
                            .get("diagram")
                            .and_then(|d| d.get("rendering"))
                            .and_then(|v| v.as_str());
                        if diagram_rendering != Some("cached-drawing") {
                            let label = u.to_string();
                            if unsupported_seen.insert(label.clone()) {
                                unsupported_kinds.push(label);
                            }
                        }
                    } else {
                        has_picture = true;
                    }
                    if image.get("anchored").and_then(|v| v.as_bool()) == Some(true) {
                        has_anchored = true;
                    }
                }
            }
        }
    });
    if has_picture {
        warnings.push(
            "Inline pictures render from their original bytes and can be deleted or newly inserted; crop, artistic effects, and non-inline text wrapping are not reproduced.".to_string(),
        );
    }
    if has_anchored {
        warnings.push(
            "Floating pictures follow their text wrapping approximately (floated left or right, or on their own line); exact positions, vertical offsets and in-front/behind layering are not reproduced.".to_string(),
        );
    }
    if !unsupported_kinds.is_empty() {
        warnings.push(format!(
            "{} content is rendered as a labeled placeholder and is not editable.",
            unsupported_kinds.join(", ")
        ));
    }
    if has_bookmarks {
        warnings.push(
            "Bookmark names are read-only; editing a paragraph that contains bookmarks preserves them but moves their start/end to the paragraph boundaries.".to_string(),
        );
    }
    warnings
}

pub fn paragraph_bookmark_names(node: &nitro_xml_opc::xml::Element) -> Vec<String> {
    children_w(node, "bookmarkStart")
        .iter()
        .filter_map(|el| get_w(Some(el), "name"))
        .collect()
}

#[cfg(test)]
mod tests {
    // Catches: the one-pass scan missing w: elements nested under other namespaces, or listing breaks and field codes in a different order than a full-tree search.
    use super::*;
    use crate::xml_util::by_name_w;
    use nitro_xml_opc::xml::parse_xml_str;

    #[test]
    fn one_pass_scan_matches_whole_tree_searches() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:x="urn:other"><w:body>
<w:p><w:r><w:br/><w:t>a</w:t></w:r><w:r><w:instrText>PAGE</w:instrText></w:r></w:p>
<mc:AlternateContent><mc:Choice><w:p><w:r><w:br w:type="textWrapping" w:clear="all"/><w:cr/></w:r></w:p></mc:Choice></mc:AlternateContent>
<x:wrap><w:tbl><w:tr><w:trPr><w:trPrChange/></w:trPr><w:tc><w:p><w:pPr><w:numPr/></w:pPr><w:r><w:instrText> HYPERLINK "x" </w:instrText><w:cr x:k="1"/></w:r></w:p></w:tc></w:tr></w:tbl></x:wrap>
<x:br/><x:numPr/>
</w:body></w:document>"#;
        let doc = parse_xml_str(xml).expect("parse");
        let scan = WordScan::of(&doc.root);
        for name in [
            "body",
            "p",
            "r",
            "t",
            "br",
            "cr",
            "instrText",
            "trPrChange",
            "numPr",
            "tbl",
            "tc",
            "object",
            "altChunk",
            "moveFrom",
            "rPrChange",
            "fldSimple",
        ] {
            assert_eq!(
                scan.has(name),
                !by_name_w(&doc.root, name).is_empty(),
                "presence of w:{name}"
            );
        }
        let same = |a: &[&Element], b: Vec<&Element>| {
            a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| std::ptr::eq(*x, *y))
        };
        assert!(same(&scan.br, by_name_w(&doc.root, "br")), "br order");
        assert!(same(&scan.cr, by_name_w(&doc.root, "cr")), "cr order");
        assert!(
            same(&scan.instr_text, by_name_w(&doc.root, "instrText")),
            "instrText order"
        );
        assert_eq!(scan.br.len(), 2, "x:br must not count as w:br");
        assert_eq!(warnings_for(&doc), warnings_from(&scan));
        let all = warnings_for(&doc);
        assert!(all.iter().any(|w| w.contains("HYPERLINK")));
        assert!(all.iter().any(|w| w.contains("Table-structure")));
    }
}
