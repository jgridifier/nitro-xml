// SPDX-License-Identifier: MIT
// Alt KeyTips (the ribbon's keyboard access, as desktop Office has it): the fixed tips, and the rule that gives every other
// control one. Pure data and one pure function, so a node test can check a tab's tips without a browser.
//
// A control is named by its test id without the `ribbon-command-` prefix (commands.js: `tid || c || o || label slug`), so the
// tips live here and the command tables stay as they are. Where a control is a split button (a face and an arrow) the tip is
// on the half Office puts it on: the arrow of a colour or Borders button, the face of Paste. A name that matches no control is
// ignored by the app and caught by loader/test/keytips.test.mjs.

/** Tab tips. Contextual tabs take two letters, as Office does (J, then D or L). Page Layout is Excel's tab from #1305. */
export const TAB_TIPS = {
  File: "F",
  Home: "H",
  Insert: "N",
  "Page Layout": "P",
  Layout: "P",
  Formulas: "M",
  Data: "A",
  Review: "R",
  Design: "G",
  Transitions: "K",
  Animations: "A",
  "Slide Show": "S",
  View: "W",
  "Shape Format": "JD",
  "Picture Format": "JP",
  "Table Design": "JT",
  "Table Layout": "JL",
  "Chart Design": "JC",
  Sparkline: "JS",
  Slicer: "JR",
  "PivotTable Analyze": "JA",
  "PivotTable Design": "JY",
};

/** Office's tips for the Clipboard and Font groups, shared by every format that has the control (Word has no Format Painter). */
const CLIP_FONT = {
  "home.paste": "V",
  "home.cut": "X",
  "home.font-name": "FF",
  "home.font-size": "FS",
  "home.grow-font": "FG",
  "home.shrink-font": "FK",
  "home.bold": "1",
  "home.italic": "2",
  "home.underline": "3",
  "home.strikethrough": "4",
  "find-open": "FD",
};

/** Fixed tips by format, then tab, then control. Anything not listed gets an automatic tip (`assignTips`). */
export const CONTROL_TIPS = {
  xlsx: {
    Home: {
      ...CLIP_FONT,
      copy: "C",
      "home.format-painter": "FP",
      "borders-menu": "B",
      "home.font-color-options": "FC",
      "home.fill-color-options": "H",
      "home.align-top": "AT",
      "home.align-middle": "AM",
      "home.align-bottom": "AB",
      "home.wrap-text": "W",
      "home.align-left": "AL",
      "home.align-center": "AC",
      "home.align-right": "AR",
      "home.orientation": "FQ",
      "home.indent-decrease": "5",
      "home.indent-increase": "6",
      "merge-menu": "M",
      "number-format": "N",
      "home.accounting": "AK",
      "home.percent": "P",
      "home.comma": "K",
      "home.decimal-increase": "0",
      "home.decimal-decrease": "9",
      "conditional-formatting": "L",
      "home.format-as-table": "T",
      "insert-options": "I",
      "delete-options": "D",
      "cells.format": "O",
      autosum: "U",
      fill: "FI",
      "home.clear-contents": "E",
      "sort-filter": "S",
    },
    Insert: { "insert.pivot-table": "V", "insert.table": "T", "insert-chart": "C", "insert.sparkline-line": "SL", "insert.sparkline-column": "SO", "insert.sparkline-winloss": "SW", "insert.slicer": "SF" },
    Formulas: {
      "formulas.insert-function": "FX",
      autosum: "U",
      "formulas.name-manager": "N",
      "formulas.trace-precedents": "P",
      "formulas.trace-dependents": "D",
      "formulas.remove-arrows": "AA",
      "formulas.evaluate": "V",
      "formulas.show-formulas": "H",
      "formulas.calculate-now": "B",
    },
    Data: {
      "data.sort-asc": "SA",
      "data.sort-desc": "SD",
      "data.sort-custom": "SS",
      "data.filter": "T",
      "data.refresh-all": "RA",
      "data.filter-clear": "C",
      "data.filter-reapply": "Y",
      "data.validation": "VV",
      "data.text-to-columns": "E",
      "data.remove-duplicates": "M",
      "data.flash-fill": "FF",
      "what-if": "W",
      "data.group": "G",
      "ungroup-menu": "U",
      "data.subtotal": "B",
      "data.show-detail": "J",
      "data.hide-detail": "H",
    },
    "Table Design": {
      "table.name": "A",
      "table.resize": "I",
      "table.remove-duplicates": "M",
      "table.to-range": "G",
      "table.header-row": "O",
      "table.total-row": "T",
      "table.banded-rows": "R",
      "table.filter-button": "B",
      "table.first-column": "Q",
      "table.last-column": "N",
      "table.banded-columns": "U",
      "table.styles": "S",
      "table.insert-slicer": "V",
    },
    Slicer: {
      "slicer.settings": "S",
      "slicer.clear": "C",
      "slicer.styles": "Q",
      columns: "O",
      sort: "T",
      "slicer.header": "H",
      "slicer.delete": "D",
    },
    Sparkline: {
      "sparkline.edit-data": "D",
      "sparkline.kind=line": "L",
      "sparkline.kind=column": "O",
      "sparkline.kind=winloss": "W",
      "sparkline.high": "H",
      "sparkline.low": "I",
      "sparkline.negative": "N",
      "sparkline.first": "F",
      "sparkline.last": "T",
      "sparkline.markers": "M",
      "sparkline.axis": "A",
      "sparkline.same-scale": "S",
      "sparkline-color": "C",
      clear: "E",
    },
    "PivotTable Analyze": {
      "pivot.expand": "E",
      "pivot.collapse": "C",
      "pivot.group": "G",
      "pivot.ungroup": "U",
      "pivot.insert-slicer": "SF",
      "pivot.refresh": "F",
      "pivot.change-source": "I",
      "pivot.clear": "W",
      "pivot.remove": "D",
      "pivot.field-list": "L",
    },
    "PivotTable Design": {
      "pivot.subtotals": "T",
      "pivot.grand-totals": "G",
      "pivot.layout": "P",
      "pivot.row-headers": "R",
      "pivot.column-headers": "H",
      "pivot.banded-rows": "B",
      "pivot.banded-columns": "U",
      "pivot.styles": "S",
    },
    Review: { "review.new-note": "N", "review.edit-note": "E", "review.delete-note": "D", "review.toggle-note": "H", "review.show-all-notes": "A", "review.protect-sheet": "PS" },
    View: { "view.gridlines": "VG", "view.headings": "VH", "freeze-panes": "F", "zoom-set": "J" },
  },
  pptx: {
    Home: {
      ...CLIP_FONT,
      "home.copy": "C",
      "home.format-painter": "FP",
      "home.font-color-options": "FC",
      // Change Case moved next to Character Spacing in the compact Font group; these two keep the tips they had before it did.
      "change-case": "H",
      "char-spacing": "R",
      "insert.slide": "I",
      "home.layout": "L",
      "home.bullets": "U",
      "home.numbering": "N",
      spacing: "K",
      "home.outdent": "AO",
      "home.indent": "AI",
      "home.align-left": "AL",
      "home.align-center": "AC",
      "home.align-right": "AR",
      "home.align-justify": "AJ",
      "align-text": "AT",
      "text-direction": "AX",
      shapes: "SH",
      arrange: "G",
      "home.shape-fill-options": "SF",
      "home.shape-outline-options": "SO",
      select: "SL",
    },
    Insert: { "insert.slide": "I", "insert.table": "T", "insert.picture": "P", "insert.shape": "SH", "insert.text-box": "X" },
    "Slide Show": { "from-beginning": "B", "from-current-slide": "C" },
  },
  docx: {
    Home: {
      ...CLIP_FONT,
      "home.copy": "C",
      // Word's Font Color is one button, not a face and an arrow.
      "home.font-color": "FC",
      "home.subscript": "5",
      "home.superscript": "6",
      "home.highlight": "I",
      "home.bullets": "U",
      "home.numbering": "N",
      spacing: "K",
      "home.outdent": "AO",
      "home.indent": "AI",
      "home.align-left": "AL",
      "home.align-center": "AC",
      "home.align-right": "AR",
      "home.align-justify": "AJ",
    },
    Insert: { "insert.table": "T", "insert.picture": "P", "insert.page-break": "B" },
  },
};

/** The id a control carries in its test id (commands.js `testId`), which is how the tips and the DOM meet. */
export const controlId = (x) => x.tid || x.c || x.o || x.l.toLowerCase().replace(/[^a-z0-9]+/g, "-");

/** Letters to try for a control, best first: each word's first letter, then the rest in order. */
function* candidates(label) {
  const words = label.toUpperCase().replace(/[^A-Z0-9 ]/g, "").split(" ").filter(Boolean);
  const rest = [...new Set(words.join("").split(""))];
  const firsts = [...new Set(words.map((w) => w[0]))];
  for (const c of [...firsts, ...rest]) yield c;
  const head = words[0] ? words[0][0] : "";
  for (const c of rest) if (head) yield head + c;
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".split("");
  for (const a of alphabet) for (const b of alphabet) yield a + b;
}

/**
 * Tips for the controls of one tab, in document order. `entries` are `{ id, label, skipAuto }`; `fixed` maps an id to its
 * tip. Fixed tips are taken first, then each remaining control gets the first free tip from its label. A tip is free when it
 * is neither equal to, a prefix of, nor prefixed by one already given, so "F" can never hide "FF". A control whose fixed tip
 * would clash with an earlier one falls back to an automatic tip (the node test asserts that never happens to the data here).
 * `skipAuto` controls (the arrow half of a split button) get a tip only when one is fixed. Returns "" for no tip.
 */
export function assignTips(entries, fixed = {}) {
  const tips = entries.map(() => "");
  const taken = [];
  const free = (t) => !taken.some((o) => o.startsWith(t) || t.startsWith(o));
  const take = (i, t) => {
    tips[i] = t;
    taken.push(t);
  };
  entries.forEach((e, i) => {
    const t = fixed[e.id];
    if (t && free(t)) take(i, t);
  });
  entries.forEach((e, i) => {
    if (tips[i] || e.skipAuto) return;
    for (const t of candidates(e.label)) {
      if (free(t)) {
        take(i, t);
        break;
      }
    }
  });
  return tips;
}
