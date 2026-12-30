// SPDX-License-Identifier: MIT
//! `{"op":"note","kind":"footnote"|"endnote","id","text"}`: the text of the note the body refers to by that id, made when
//! there is none. A blank line in `text` starts another paragraph.

use serde_json::Value;

use nitro_xml_opc::xml::{ns, parse_xml_str, Node};

use super::package::{PackageEdit, DOCUMENT};
use super::styles;
use crate::default_styles::note_styles;
use crate::xml_util::get_w;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub(super) fn apply(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let get = |key: &str| op.get(key).and_then(Value::as_str).unwrap_or("");
    let (kind, id) = (get("kind"), get("id"));
    let (group, name) = match kind {
        "footnote" => ("footnotes", "Footnote"),
        "endnote" => ("endnotes", "Endnote"),
        other => return Err(format!("unknown kind of note {other:?}")),
    };
    let rel =
        format!("http://schemas.openxmlformats.org/officeDocument/2006/relationships/{group}");
    let part = match package.related_part(DOCUMENT, &rel)? {
        Some(part) => part,
        None => {
            // The two lines Word draws above notes are notes themselves.
            let line = |id: i64, what: &str| {
                format!(
                    r#"<w:{kind} w:type="{what}" w:id="{id}"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:{what}/></w:r></w:p></w:{kind}>"#
                )
            };
            let part = format!("word/{group}.xml");
            package.put_part(
                &part,
                &format!(
                    r#"<w:{group} xmlns:w="{}">{}{}</w:{group}>"#,
                    ns::W,
                    line(-1, "separator"),
                    line(0, "continuationSeparator")
                ),
                &format!(
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.{group}+xml"
                ),
            )?;
            package.relate(DOCUMENT, &rel, &format!("{group}.xml"), false)?;
            part
        }
    };
    let style_root = styles::root(package)?;
    styles::add(style_root, &format!("{name}Text"), &note_styles(name, kind))?;

    let mark = format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{name}Reference"/><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Ref/></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r>"#
    );
    let lines: String = get("text")
        .split('\n')
        .enumerate()
        .map(|(i, line)| {
            format!(
                r#"<w:p><w:pPr><w:pStyle w:val="{name}Text"/></w:pPr>{}<w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                if i == 0 { mark.as_str() } else { "" },
                escape(line)
            )
        })
        .collect();
    let note = parse_xml_str(&format!(
        r#"<w:{kind} xmlns:w="{}" w:id="{}">{lines}</w:{kind}>"#,
        ns::W,
        escape(id)
    ))
    .map_err(|e| e.to_string())?
    .root;
    let root = package
        .part(&part)?
        .ok_or_else(|| format!("{part} missing"))?;
    let is_it = |n: &Node| matches!(n, Node::Element(e) if e.local == kind && get_w(Some(e), "id").as_deref() == Some(id));
    match root.children.iter().position(is_it) {
        Some(at) => root.children[at] = Node::Element(note),
        None => root.children.push(Node::Element(note)),
    }
    Ok(())
}

/// The largest id the package's notes of `kind` use, by the parsed model: a new note takes the next.
pub fn last_id(notes: Option<&[Value]>) -> i64 {
    notes
        .unwrap_or(&[])
        .iter()
        .filter_map(|n| n.get("id")?.as_str()?.parse().ok())
        .max()
        .unwrap_or(0)
}
