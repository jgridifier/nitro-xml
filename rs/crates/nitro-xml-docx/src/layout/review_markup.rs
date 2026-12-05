// SPDX-License-Identifier: MIT
//! All Markup painting for tracked changes (#628): insertions are underlined and deletions
//! struck through in a per-author colour. Applied as a model projection ahead of the layout
//! adapter, so layout, measurement and pagination all see the same view the user picked.

use serde_json::{json, Value};

use crate::body::DocumentModel;

/// Reviewer colours (distinct, readable on white).
pub const AUTHOR_PALETTE: [&str; 12] = [
    "#C0392B", "#1F6FEB", "#2E8B57", "#8E44AD", "#D35400", "#16A085", "#B7950B", "#C2185B",
    "#00695C", "#5D4037", "#455A64", "#3949AB",
];

/// Colour for `author`, derived from the name alone (FNV-1a) so an author keeps one colour
/// whatever else is in the document: accepting another reviewer's changes or resolving a
/// comment never recolours anyone. Revisions, comments and the panes all use this.
pub fn author_color(author: &str) -> &'static str {
    let mut h: u32 = 0x811c_9dc5;
    for b in author.trim().to_lowercase().bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    AUTHOR_PALETTE[(h as usize) % AUTHOR_PALETTE.len()]
}

fn paragraphs_mut(blocks: &mut [Value], f: &mut dyn FnMut(&mut Value)) {
    for block in blocks {
        match block.get("type").and_then(|t| t.as_str()) {
            Some("paragraph") => f(block),
            Some("table") => {
                if let Some(rows) = block.get_mut("rows").and_then(|r| r.as_array_mut()) {
                    for row in rows {
                        let Some(cells) = row.as_array_mut() else {
                            continue;
                        };
                        for cell in cells {
                            if let Some(ps) =
                                cell.get_mut("paragraphs").and_then(|p| p.as_array_mut())
                            {
                                for p in ps {
                                    f(p);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Every paragraph (body and table cells) in document order.
pub fn paragraph_refs(blocks: &[Value]) -> Vec<&Value> {
    let mut out = Vec::new();
    for block in blocks {
        match block.get("type").and_then(|t| t.as_str()) {
            Some("paragraph") => out.push(block),
            Some("table") => {
                for row in block
                    .get("rows")
                    .and_then(|r| r.as_array())
                    .into_iter()
                    .flatten()
                {
                    for cell in row.as_array().into_iter().flatten() {
                        for p in cell
                            .get("paragraphs")
                            .and_then(|p| p.as_array())
                            .into_iter()
                            .flatten()
                        {
                            out.push(p);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Distinct run-revision authors in document order.
pub fn revision_authors(blocks: &[Value]) -> Vec<String> {
    let mut authors: Vec<String> = Vec::new();
    for p in paragraph_refs(blocks) {
        for run in p
            .get("runs")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
        {
            if let Some(a) = run
                .get("revision")
                .and_then(|r| r.get("author"))
                .and_then(|a| a.as_str())
            {
                if !authors.iter().any(|x| x == a) {
                    authors.push(a.to_owned());
                }
            }
        }
    }
    authors
}

fn has_run_revision(blocks: &[Value]) -> bool {
    paragraph_refs(blocks).into_iter().any(|p| {
        p.get("runs")
            .and_then(|r| r.as_array())
            .is_some_and(|runs| {
                runs.iter().any(|r| {
                    matches!(
                        r.get("revision")
                            .and_then(|v| v.get("kind"))
                            .and_then(|v| v.as_str()),
                        Some("insert" | "delete" | "moveTo" | "moveFrom")
                    )
                })
            })
    })
}

/// Mark inserted runs underlined and deleted runs struck through, in author colours.
/// Returns `None` when the document has no run revisions (nothing to clone or paint).
pub fn apply_review_markup(model: &DocumentModel) -> Option<DocumentModel> {
    if !has_run_revision(&model.blocks) {
        return None;
    }
    let mut out = super::review_display::clone_model(model);
    paragraphs_mut(&mut out.blocks, &mut |p| {
        let Some(runs) = p.get_mut("runs").and_then(|r| r.as_array_mut()) else {
            return;
        };
        for run in runs {
            let Some(rev) = run.get("revision") else {
                continue;
            };
            let kind = rev
                .get("kind")
                .and_then(|k| k.as_str())
                .unwrap_or("")
                .to_owned();
            let author = rev.get("author").and_then(|a| a.as_str()).unwrap_or("");
            let color = author_color(author);
            let Some(obj) = run.as_object_mut() else {
                continue;
            };
            match kind.as_str() {
                "insert" | "moveTo" => {
                    obj.insert("underline".into(), json!(true));
                    obj.insert("color".into(), json!(color));
                }
                "delete" | "moveFrom" => {
                    obj.insert("strike".into(), json!(true));
                    obj.insert("color".into(), json!(color));
                }
                _ => {}
            }
        }
    });
    Some(out)
}

/// `#RRGGBB` as a translucent CSS colour: strong while the comment is open, faint once resolved.
fn comment_tint(hex: &str, resolved: bool) -> String {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let alpha = if resolved { 0.10 } else { 0.28 };
    format!(
        "rgba({},{},{},{alpha})",
        (n >> 16) & 255,
        (n >> 8) & 255,
        n & 255
    )
}

/// Tag every run that carries a comment with the comment's tint (the thread starter's author
/// colour), so the painter can highlight the range and link it to its card.
/// Returns `None` when the document has no anchored comments.
pub fn apply_comment_highlights(model: &DocumentModel) -> Option<DocumentModel> {
    let comments = model.comments.as_deref().filter(|c| !c.is_empty())?;
    let info: std::collections::HashMap<&str, (&str, bool)> = comments
        .iter()
        .filter_map(|c| {
            Some((
                c.get("id")?.as_str()?,
                (
                    c.get("author").and_then(|a| a.as_str()).unwrap_or(""),
                    c.get("resolved").and_then(|r| r.as_bool()).unwrap_or(false),
                ),
            ))
        })
        .collect();
    let mut out = super::review_display::clone_model(model);
    let mut any = false;
    paragraphs_mut(&mut out.blocks, &mut |p| {
        let Some(runs) = p.get_mut("runs").and_then(|r| r.as_array_mut()) else {
            return;
        };
        for run in runs {
            let first = run
                .get("commentIds")
                .and_then(|v| v.as_array())
                .and_then(|ids| {
                    ids.iter()
                        .filter_map(|v| v.as_str())
                        .find(|i| info.contains_key(i))
                })
                .map(str::to_owned);
            let (Some(first), Some(obj)) = (first, run.as_object_mut()) else {
                continue;
            };
            // The thread starter owns the colour: the first listed comment on the run.
            let order = comments
                .iter()
                .filter_map(|c| c.get("id").and_then(|i| i.as_str()))
                .find(|id| {
                    obj.get("commentIds")
                        .and_then(|v| v.as_array())
                        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(id)))
                })
                .unwrap_or(&first)
                .to_owned();
            let (author, resolved) = info[order.as_str()];
            obj.insert(
                "commentColor".into(),
                json!(comment_tint(author_color(author), resolved)),
            );
            any = true;
        }
    });
    any.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_deleted_and_inserted_text_painting_identically() {
        // Catches: deletions and insertions running together with no markup ("USD 250,000,000USD 300,000,000").
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let bytes = std::fs::read(root.join("fixtures/real/docx/poi-delins.docx")).unwrap();
        let loaded = crate::body::read_package(&bytes).unwrap();
        let marked = apply_review_markup(&loaded.model).expect("fixture has run revisions");
        let mut saw_del = false;
        let mut saw_ins = false;
        for p in paragraph_refs(&marked.blocks) {
            for run in p
                .get("runs")
                .and_then(|r| r.as_array())
                .into_iter()
                .flatten()
            {
                match run
                    .get("revision")
                    .and_then(|r| r.get("kind"))
                    .and_then(|k| k.as_str())
                {
                    Some("delete") => {
                        saw_del = true;
                        assert_eq!(run["strike"], true);
                        assert!(run["color"].as_str().unwrap().starts_with('#'));
                    }
                    Some("insert") => {
                        saw_ins = true;
                        assert_eq!(run["underline"], true);
                    }
                    _ => {}
                }
            }
        }
        assert!(saw_del && saw_ins);
        assert!(apply_review_markup(
            &crate::body::read_package(
                &std::fs::read(root.join("fixtures/generated/docx/pages_10.docx")).unwrap()
            )
            .unwrap()
            .model
        )
        .is_none());
    }
}
