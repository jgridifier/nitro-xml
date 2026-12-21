// SPDX-License-Identifier: MIT
//! Insert > Equation in Word (#1441): an equation run at the caret, and changing the one beside it.
//!
//! The run holds the equation as Office Math (`{ omml, display }`, as the reader models one), built from linear text
//! the way Word's equation editor takes it. An equation on an empty line is displayed (`m:oMathPara`), one in a line
//! of text is inline (`m:oMath`).

use nitro_xml_opc::edit::EditError;
use nitro_xml_render::math::{from_omml, parse_linear, to_linear, to_omml};
use serde_json::{json, Value};

use super::host::DocxHost;

/// The longest linear text an equation takes.
pub const MAX_LINEAR_CHARS: usize = 4000;

/// How Word writes a math run's font.
const WORD_MATH_RPR: &str =
    r#"<w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr>"#;

/// The run's `equation` value for `linear`, as the reader would model the same equation from a file.
pub fn equation_value(linear: &str, display: bool) -> Result<Value, EditError> {
    let linear = linear.trim();
    if linear.is_empty() {
        return Err(EditError::refused(
            "equation_empty",
            "give the equation as `linear` text, such as x=(-b±√(b^2-4ac))/2a",
        ));
    }
    if linear.chars().count() > MAX_LINEAR_CHARS {
        return Err(EditError::refused(
            "equation_too_long",
            format!("an equation is at most {MAX_LINEAR_CHARS} characters"),
        ));
    }
    let omml = to_omml(&parse_linear(linear), display, &|_| {
        WORD_MATH_RPR.to_owned()
    });
    let el = crate::equation::omml_element(&omml).ok_or_else(|| EditError::Other {
        message: "equation did not build".into(),
    })?;
    Ok(json!({
        "omml": crate::xml_util::serialize_element(&el),
        "display": display,
    }))
}

/// Byte offset where each run starts in the paragraph's plain text.
fn run_starts(runs: &[Value]) -> Vec<usize> {
    let mut pos = 0;
    runs.iter()
        .map(|r| {
            let at = pos;
            pos += r.get("text").and_then(|t| t.as_str()).map_or(0, str::len);
            at
        })
        .collect()
}

/// Insert the equation `linear` at byte `offset` of paragraph `block_index`: displayed when the paragraph has no
/// text, inline otherwise. Returns the new run's index.
pub fn insert_equation(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
    linear: &str,
) -> Result<usize, EditError> {
    let block = host.block_at(block_index).ok_or_else(|| EditError::Other {
        message: format!("block {block_index} missing"),
    })?;
    let empty = block
        .get("runs")
        .and_then(|r| r.as_array())
        .is_none_or(|runs| {
            runs.iter().all(|r| {
                r.get("text")
                    .and_then(|t| t.as_str())
                    .is_none_or(|t| t.trim().is_empty())
                    && r.get("image").is_none()
                    && r.get("equation").is_none()
            })
        });
    let value = equation_value(linear, empty)?;
    super::text::insert_atom_run(host, block_index, offset, "equation", value)
}

/// The equation beside byte `offset` of paragraph `block_index` (the one right after the caret, else right before
/// it): its run index, linear text and whether it is displayed. `None` when there is none, or the editor cannot
/// read it whole.
pub fn equation_at(
    host: &DocxHost,
    block_index: usize,
    offset: usize,
) -> Option<(usize, String, bool)> {
    let runs = host.block_at(block_index)?.get("runs")?.as_array()?;
    let starts = run_starts(runs);
    let at = |i: usize| -> Option<(usize, String, bool)> {
        let eq = runs.get(i)?.get("equation")?;
        let el = crate::equation::omml_element(eq.get("omml")?.as_str()?)?;
        let read = from_omml(&el);
        (read.lossless && !read.expr.is_empty()).then(|| (i, to_linear(&read.expr), read.display))
    };
    let after = (0..runs.len()).find(|&i| starts[i] == offset && runs[i].get("equation").is_some());
    let before = (0..runs.len())
        .rev()
        .find(|&i| starts[i] == offset && runs[i].get("equation").is_some());
    after.and_then(at).or_else(|| before.and_then(at))
}

/// Change the equation in run `run_index` of paragraph `block_index` to `linear`, keeping whether it is displayed.
pub fn set_equation(
    host: &mut DocxHost,
    block_index: usize,
    run_index: usize,
    linear: &str,
) -> Result<(), EditError> {
    let block = host
        .paragraph_mut(block_index)
        .map_err(|message| EditError::Other { message })?;
    let run = block
        .get_mut("runs")
        .and_then(|r| r.as_array_mut())
        .and_then(|r| r.get_mut(run_index))
        .filter(|r| r.get("equation").is_some())
        .ok_or_else(|| {
            EditError::refused(
                "equation_not_selected",
                "put the caret beside an equation first",
            )
        })?;
    let display = run["equation"]
        .get("display")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    run["equation"] = equation_value(linear, display)?;
    host.mark_touched(block_index);
    Ok(())
}

/// `linear` text, or a gallery equation by its `builtin` name.
fn requested_linear(args: &Value) -> Result<String, EditError> {
    if let Some(name) = args.get("builtin").and_then(|v| v.as_str()) {
        return nitro_xml_render::math::BUILT_IN
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
            .map(|(_, l)| (*l).to_owned())
            .ok_or_else(|| {
                EditError::refused(
                    "equation_builtin",
                    format!(
                        "`builtin` is one of {}",
                        nitro_xml_render::math::BUILT_IN
                            .iter()
                            .map(|(n, _)| *n)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            });
    }
    Ok(args
        .get("linear")
        .or_else(|| args.get("value"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned())
}

/// `insertEquation` {blockIndex, offset, linear | builtin} and `editEquation` {blockIndex, offset, linear | builtin}
/// (the equation beside the caret at `offset`).
pub fn register_equation_commands(registry: &mut nitro_xml_opc::edit::CommandRegistry) {
    use super::text::{block_index, host_mut, text_change, usize_arg};
    use nitro_xml_opc::edit::Command;
    registry.register(
        Command::stub("insertEquation", "insertEquation").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = block_index(args)?;
            let linear = requested_linear(args)?;
            insert_equation(h, bi, usize_arg(args, "offset").unwrap_or(0), &linear)?;
            Ok(text_change(format!("insertEquation {bi}")))
        }),
    );
    registry.register(
        Command::stub("editEquation", "editEquation").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = block_index(args)?;
            let linear = requested_linear(args)?;
            let offset = usize_arg(args, "offset").unwrap_or(0);
            let (run, _, _) = equation_at(h, bi, offset).ok_or_else(|| {
                EditError::refused(
                    "equation_not_selected",
                    "put the caret beside an equation first",
                )
            })?;
            set_equation(h, bi, run, &linear)?;
            Ok(text_change(format!("editEquation {bi}")))
        }),
    );
}
