// SPDX-License-Identifier: MIT
//! Shell ops for the spellcheck overlay (#685). Read-only with respect to the document:
//! none of these touch the model, undo history or dirty state, except `docx-spell-replace`
//! which is an ordinary edit (one undo step).

use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::Handle;
use crate::text::spell_check::Token;

fn bad(msg: &str) -> JsValue {
    JsValue::from_str(msg)
}

fn tok_json(t: &Token) -> Value {
    json!([t.start, t.end, t.word])
}

impl Handle {
    /// Returns `None` when `op` is not a spell op.
    pub(crate) fn spell_op(&mut self, op: &str, arg: &str) -> Option<Result<String, JsValue>> {
        if !op.starts_with("spell-") && !matches!(op, "docx-spell-replace" | "pptx-spell-replace") {
            return None;
        }
        Some(self.spell_op_inner(op, arg))
    }

    fn spell_op_inner(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        match op {
            // arg: the word list, one word per line.
            "spell-dict" => {
                let n = self.spell.load_words(arg);
                Ok(json!({ "n": n }).to_string())
            }
            "spell-status" => Ok(json!({
                "loaded": self.spell.loaded(),
                "words": self.spell.len(),
                "user": self.spell.user_words(),
            })
            .to_string()),
            // arg: JSON array of paragraph strings -> candidate words per paragraph
            // (skip rules applied) for a host-supplied checker.
            "spell-tokens" => {
                let paras = parse_strings(arg)?;
                let t: Vec<Value> = paras
                    .iter()
                    .map(|p| {
                        Value::Array(
                            crate::text::spell_check::tokenize(p)
                                .iter()
                                .map(tok_json)
                                .collect(),
                        )
                    })
                    .collect();
                Ok(json!({ "t": t }).to_string())
            }
            // arg: JSON array of paragraph strings -> misspelled tokens per paragraph.
            "spell-check" => {
                let paras = parse_strings(arg)?;
                let t: Vec<Value> = paras
                    .iter()
                    .map(|p| Value::Array(self.spell.check(p).iter().map(tok_json).collect()))
                    .collect();
                Ok(json!({ "t": t, "loaded": self.spell.loaded() }).to_string())
            }
            // arg: JSON array of paragraph block ids -> { d: document default language,
            // p: per-paragraph `w:lang` of its first language-tagged run (or null) }.
            "spell-lang" => {
                let bids = parse_strings(arg)?;
                if self.spell.default_lang.is_none() {
                    self.spell.default_lang = Some(
                        nitro_xml_docx::proofing_lang::default_proofing_language(&self.bytes),
                    );
                }
                let p: Vec<Value> = bids
                    .iter()
                    .map(|b| json!(self.docx.as_ref().and_then(|d| d.paragraph_language(b))))
                    .collect();
                Ok(json!({ "d": self.spell.default_lang, "p": p }).to_string())
            }
            "spell-suggest" => Ok(json!({ "s": self.spell.suggest(arg, 5) }).to_string()),
            "spell-ignore" => {
                self.spell.ignore(arg);
                Ok("{}".into())
            }
            "spell-add" => {
                self.spell.add_user_word(arg);
                Ok(json!({ "user": self.spell.user_words() }).to_string())
            }
            // arg: `bid1:shown1:total1:bid2:shown2:total2:replacement` (same addressing as
            // docx-sel-replace); one undo step.
            "docx-spell-replace" => self.docx_spell_replace(arg),
            // arg: `shapeId:off1:off2:replacement` (code-point offsets in the shape's flat text).
            "pptx-spell-replace" => self.pptx_spell_replace(arg),
            _ => Err(bad("unknown spell op")),
        }
    }

    fn pptx_spell_replace(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes).map_err(|e| bad(&e))?;
        let parts: Vec<&str> = arg.rsplitn(4, ':').collect();
        if parts.len() < 4 || parts[0].is_empty() {
            return Ok("{}".into());
        }
        let (Ok(off2), Ok(off1)) = (parts[1].parse::<usize>(), parts[2].parse::<usize>()) else {
            return Ok("{}".into());
        };
        let k = pptx
            .replace_range_with_text(parts[3], off1, off2, parts[0])
            .map_err(|e| bad(&e))?;
        self.refresh_office_view()?;
        self.sync_office_tabs();
        crate::handle::process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("k".into(), k);
        }
        Ok(payload.to_string())
    }

    fn docx_spell_replace(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        docx.ensure_edit(&self.bytes).map_err(|e| bad(&e))?;
        let parts: Vec<&str> = arg.splitn(7, ':').collect();
        if parts.len() < 7 || parts[6].is_empty() {
            return Ok("{}".into());
        }
        let num = |i: usize| parts[i].parse::<usize>().ok();
        let (Some(s1), Some(t1), Some(s2), Some(t2)) = (num(1), num(2), num(4), num(5)) else {
            return Ok("{}".into());
        };
        let k = docx.replace_range_text((parts[0], s1, t1), (parts[3], s2, t2), parts[6]);
        if k.is_none() {
            return Ok("{}".into());
        }
        self.refresh_office_view()?;
        self.sync_office_tabs();
        crate::handle::process_frame(self);
        self.shell.touch_chrome_rest();
        let k = self.docx.as_mut().and_then(|d| d.caret_json()).or(k);
        let mut payload = serde_json::from_str::<Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| json!({}));
        if let (Some(k_val), Some(obj)) = (k, payload.as_object_mut()) {
            obj.insert("k".into(), k_val);
        }
        Ok(payload.to_string())
    }
}

fn parse_strings(arg: &str) -> Result<Vec<String>, JsValue> {
    serde_json::from_str(arg).map_err(|e| bad(&format!("bad spell arg: {e}")))
}
