// SPDX-License-Identifier: MIT
// Excel's Paste options that the editor can do, as the cells one Paste writes (`setCellBlock`: input texts only, so one
// undo step). Paste writes the copied cells' formulas (references shift with the move) or, for text from outside, the
// text. Values writes the text as displayed, never a formula. Formulas is the copied formulas without a cut's move.
// Transpose swaps rows and columns of values; a block with formulas is refused (their references would have to be
// rewritten) rather than pasted wrong. Formatting (formats, merges and conditional formats of cells copied in this
// workbook, no values) and a plain Paste of cells copied here (formats, merges and validations along with the values) are
// the engine's `pasteCells`, written by the input proxy, not blocks of text. Not done, because the model cannot: Paste
// Special, Paste Link, Column Widths.

export const PASTE_MODES = Object.assign(Object.create(null), { "home.paste-values": "values", "home.paste-formulas": "formulas", "home.paste-transpose": "transpose", "home.paste-formatting": "formats" });

/** @param {string} message @param {string} code */
const refusal = (code, message) => Object.assign(new Error(message), { code });

/**
 * @param {"values"|"formulas"|"transpose"} mode
 * @param {{ text: string, copied: { rows: string[][], row?: number, col?: number } | null, copiedText: string, parse: (t: string) => string[][] }} o
 *   `copied` is the last in-app copy (input texts), `copiedText` the text it put on the clipboard; they are the
 *   copied cells only when the clipboard still holds that text.
 * @returns {{ rows: string[][], from: object | null }}
 */
export function pasteBlock(mode, o) {
  const ours = !!o.copied && o.text === o.copiedText;
  if (mode === "values") return { rows: o.parse(o.text), from: null };
  if (mode === "formulas") return ours ? { rows: o.copied.rows, from: o.copied } : { rows: o.parse(o.text), from: null };
  if (mode === "transpose") {
    const rows = ours ? o.copied.rows : o.parse(o.text);
    if (rows.some((r) => r.some((c) => typeof c === "string" && c.startsWith("="))))
      throw refusal("paste_transpose_formulas", "Transpose pastes values only; this block holds formulas. Paste Values first, then Transpose.");
    const width = Math.max(0, ...rows.map((r) => r.length));
    return { rows: Array.from({ length: width }, (_, c) => rows.map((r) => (c < r.length ? r[c] : ""))), from: null };
  }
  throw new Error(`xlsx paste: unknown mode ${mode}`);
}
