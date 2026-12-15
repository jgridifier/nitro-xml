// SPDX-License-Identifier: MIT
// Home > Cells > Format (xlsx): the questions behind Row Height, Column Width and Default Width, AutoFit, and the sheet
// items (Rename, Move or Copy, Tab Color, Unhide Sheet). The engine does the work: a dialog's answer goes back as one chrome
// command (`format.row-height:<points>`, `format.column-width:<characters>`, `format.default-width:<characters>`) that sizes
// the selection and is one undo step; the engine refuses a bad answer and the refusal reaches the host as `nitro-error`.
// Hide / Unhide Rows and Columns and Hide Sheet need no question and go straight to the engine.
const MDW = 7; // DEFAULT_MAX_DIGIT_WIDTH: pixels per character of the default font
const COL_PAD_PX = 5; // Excel's column width counts the digits only, not the five pixels of cell padding
const DEFAULT_ROW_PT = 15;
const DEFAULT_COL_CHARS = 8.43;
const MAX_AUTOFIT_ROWS = 100000;

const colIndex = (label) => [...label.toUpperCase()].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0) - 1;

/** `B2:C4`, `B2`, `3:5` or `B:C` as `{ rows: [a, b] | null, cols: [a, b] | null }`, zero-based; null when it is none of them. */
function parseRef(ref) {
  let m = /^([A-Za-z]+)(\d+)(?::([A-Za-z]+)(\d+))?$/.exec(ref);
  if (m) {
    const [c0, c1] = [colIndex(m[1]), colIndex(m[3] ?? m[1])];
    const [r0, r1] = [Number(m[2]) - 1, Number(m[4] ?? m[2]) - 1];
    return { rows: [Math.min(r0, r1), Math.max(r0, r1)], cols: [Math.min(c0, c1), Math.max(c0, c1)] };
  }
  m = /^(\d+):(\d+)$/.exec(ref);
  if (m) return { rows: [Math.min(m[1], m[2]) - 1, Math.max(m[1], m[2]) - 1], cols: null };
  m = /^([A-Za-z]+):([A-Za-z]+)$/.exec(ref);
  if (m) return { rows: null, cols: [Math.min(colIndex(m[1]), colIndex(m[2])), Math.max(colIndex(m[1]), colIndex(m[2]))] };
  return null;
}

export function attach(el) {
  const sr = el.shadowRoot;
  if (!sr || el._nxHomeCells || !el._nxModal) return;
  el._nxHomeCells = 1;
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const inner = el.shellAction.bind(el);

  /** The first row or column of the selection (`kind` "row" | "col"), which the size dialogs show; 0 when it is whole the other way. */
  async function firstLine(kind) {
    const sel = ((await inner("ui")) || {}).ui?.selection || "";
    const r = parseRef(sel.split(",")[0].trim());
    if (!r) throw new Error(`The selection \`${sel}\` is not a cell range`);
    return (kind === "row" ? r.rows : r.cols)?.[0] ?? 0;
  }
  /** Every row or column the selection touches (AutoFit's lines), zero-based and ascending. */
  async function touchedLines(kind) {
    const sel = ((await inner("ui")) || {}).ui?.selection || "";
    const out = new Set();
    for (const part of sel.split(",")) {
      const r = parseRef(part.trim());
      if (!r) throw new Error(`The selection \`${sel}\` is not a cell range`);
      // A whole-row selection touches every column (and the reverse): AutoFit of a whole sheet's columns is not offered.
      const span = kind === "row" ? r.rows : r.cols;
      if (!span) throw Object.assign(new Error(`Select cells in the ${kind === "row" ? "rows" : "columns"} to fit.`), { code: "autofit_selection" });
      if (kind === "row" && out.size + (span[1] - span[0] + 1) > MAX_AUTOFIT_ROWS) {
        throw Object.assign(new Error(`${span[1] - span[0] + 1} rows are too many for one command: select at most ${MAX_AUTOFIT_ROWS} rows`), { code: "too_many_rows" });
      }
      for (let i = span[0]; i <= span[1]; i++) out.add(i);
    }
    return [...out].sort((x, y) => x - y);
  }

  /** The size of the first selected line as the dialog states it: points for a row, characters for a column. */
  function currentSize(kind, index) {
    const h = sr.querySelector(`${kind === "col" ? ".xg-hdr-col" : ".xg-hdr-row"} .xg-hd[data-index="${index}"]`);
    if (!h) return kind === "col" ? DEFAULT_COL_CHARS : DEFAULT_ROW_PT;
    const zoom = ((el.document._position && el.document._position.zoom) || 100) / 100;
    const r = h.getBoundingClientRect();
    return kind === "col" ? Math.max(0, Math.round(((r.width / zoom - COL_PAD_PX) / MDW) * 100) / 100) : Math.round((r.height / zoom) * 0.75 * 100) / 100;
  }

  /** Ask for a number; resolves to the typed text, or null when cancelled. The engine judges the answer. */
  const askNumber = (title, label, value, testid) => {
    let input;
    return el._nxModal(
      title,
      () => {
        const f = document.createElement("label");
        f.className = "nx-cs-body";
        f.append(document.createTextNode(label));
        input = document.createElement("input");
        input.type = "text";
        input.inputMode = "decimal";
        input.value = String(value);
        input.dataset.testid = testid;
        input.setAttribute("aria-label", title);
        input.dataset.autofocus = "";
        f.appendChild(input);
        return f;
      },
      [["OK", () => input.value, true], ["Cancel", null]],
      "dialog",
      true,
    );
  };

  /** Dialog, then one command carrying the answer. A cancelled dialog changes nothing. */
  async function sized(id, title, label, value, testid) {
    const answer = await askNumber(title, label, value, testid);
    if (answer === null) return { ui: null };
    try {
      return await inner("cmd", `${id}:${answer.trim()}`);
    } finally {
      (el._nxpTa || sr.querySelector(".v")).focus({ preventScroll: true });
    }
  }

  async function autofit(kind) {
    const lines = await touchedLines(kind);
    if (!el._nxHeaderAutoFit) throw new Error("AutoFit is not available in this view");
    await el._nxHeaderAutoFit(kind, lines);
    return { ui: null };
  }

  const tabs = (name) => {
    if (!el._nxSheetTabs) throw new Error("The sheet tabs are not available in this view");
    return el._nxSheetTabs[name]().then(() => ({ ui: null }));
  };

  el.shellAction = async (op, arg = "") => {
    if (op !== "cmd" || editing()) return inner(op, arg);
    switch (arg) {
      case "format.row-height": {
        return sized(arg, "Row Height", "Row height (points):", currentSize("row", await firstLine("row")), "home-cells-input");
      }
      case "format.column-width": {
        return sized(arg, "Column Width", "Column width (characters):", currentSize("col", await firstLine("col")), "home-cells-input");
      }
      case "format.default-width":
        return sized(arg, "Standard Width", "Standard column width (characters):", DEFAULT_COL_CHARS, "home-cells-input");
      case "format.autofit-rows":
        return autofit("row");
      case "format.autofit-columns":
        return autofit("col");
      case "sheet.rename":
        return tabs("rename");
      case "sheet.move-copy":
        return tabs("moveCopy");
      case "sheet.tab-color":
        return tabs("tabColor");
      case "sheet.unhide":
        return tabs("unhide");
      default:
        return inner(op, arg);
    }
  };
}
