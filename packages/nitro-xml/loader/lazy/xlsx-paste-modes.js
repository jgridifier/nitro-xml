// SPDX-License-Identifier: MIT
// Excel's Paste options, by name. Cells copied in this workbook go to the engine's `pasteCells` as a spec (`specOf`): its mode,
// Transpose, Keep Column Widths, and what the Paste Special dialog adds (Operation, Skip blanks). Text from outside, a cut
// that has moved, and a copy too large for a snapshot are blocks of input texts (`setCellBlock`, `pasteBlock`), which can only do
// Paste, Values, Formulas and Transpose of values.

/** The Paste commands of the ribbon and the menus, by the option each one is. */
export const PASTE_MODES = Object.assign(Object.create(null), {
  "home.paste-values": "values",
  "home.paste-values-number": "valuesNumberFormats",
  "home.paste-values-source": "valuesSourceFormats",
  "home.paste-formulas": "formulas",
  "home.paste-formulas-number": "formulasNumberFormats",
  "home.paste-no-borders": "noBorders",
  "home.paste-column-widths": "columnWidths",
  "home.paste-transpose": "transpose",
  "home.paste-formatting": "formats",
  "home.paste-link": "link",
});

/** What the Paste Options button offers for cells copied here, in Excel's order. */
export const CLIP_OPTIONS = ["all", "formulas", "formulasNumberFormats", "noBorders", "columnWidths", "transpose", "values", "valuesNumberFormats", "valuesSourceFormats", "formats", "link"];
/** What a block of text can be pasted as. */
export const TEXT_OPTIONS = ["all", "values", "formulas", "transpose"];

/** The `pasteCells` arguments of an option; the dialog's own spec passes through. */
export const specOf = (mode) => (typeof mode !== "string" ? mode : mode === "transpose" ? { mode: "all", transpose: true } : mode === "columnWidths" ? { mode: "all", keepColumnWidths: true } : { mode });

/** Whether an engine mode writes the copied formulas. */
export const needsFormulas = (mode) => mode === "all" || mode === "noBorders" || mode === "formulas" || mode === "formulasNumberFormats";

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
