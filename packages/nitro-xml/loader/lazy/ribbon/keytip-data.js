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
  References: "S",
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
  "Header & Footer": "JH",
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
      // V opens the Paste menu, as in Office (then P pastes, V pastes values).
      "paste-options": "V",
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
      "pivot.calculated-field": "J",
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
      "paste-options": "V",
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
      // Word's Paste is one button, not a split.
      "home.paste": "V",
      "home.copy": "C",
      "home.subscript": "5",
      "home.superscript": "6",
      "home.highlight-options": "I",
      "home.shading-options": "H",
      "bullets-options": "U",
      "numbering-options": "N",
      "home.multilevel": "M",
      "home.marks": "8",
      borders: "B",
      spacing: "K",
      "change-case": "7",
      "home.clear-format": "E",
      "home.outdent": "AO",
      "home.indent": "AI",
      "home.align-left": "AL",
      "home.align-center": "AC",
      "home.align-right": "AR",
      "home.align-justify": "AJ",
      "home.replace": "R",
      select: "SL",
    },
    Insert: { "insert.table": "T", "insert.picture": "P", "insert.page-break": "B", "insert.blank-page": "NP", link: "I", "insert.header": "H", "insert.footer": "O", "insert.page-number": "NU", "insert.drop-cap": "RC", "insert.date": "D" },
    Design: { "design.theme": "TH", "design.colors": "TC", "design.fonts": "TF", "design.watermark": "PW", "design.page-color-options": "PC", "design.page-borders": "PB" },
    References: { "references.toc": "T", "references.toc=update": "U", "references.footnote": "F", "references.endnote": "E", "references.caption": "P" },
    Layout: { "layout.margins": "M", "layout.orientation": "O", "layout.size": "SZ", "layout.columns": "J", "insert.break": "B" },
    "Picture Format": { "picture.change": "E", "format.alt-text": "AT", "picture.wrap": "TW", "picture.position": "PO", "picture.delete": "D", "picture-rotate": "AY", "picture.crop": "V", "picture.reset": "Q", "format.rotation": "N", "format.height": "H", "format.width": "W" },
    "Header & Footer": { "insert.header": "H", "insert.footer": "O", "insert.page-number": "NU", "insert.date-field": "D", "insert.picture": "P", "go-to-header": "G", "go-to-footer": "J", "headerfooter.first": "A", "headerfooter.odd-even": "V", "headerfooter.header-distance": "T", "headerfooter.footer-distance": "B", "close-header-footer": "C" },
    "Table Design": { "tabledesign.styles": "S", "tabledesign.shading-options": "H", "tabledesign.borders": "B" },
    "Table Layout": {
      "tablelayout.row-above": "A", "tablelayout.row-below": "E", "tablelayout.col-left": "L", "tablelayout.col-right": "R", "tablelayout.merge": "M", "tablelayout.split": "P",
      "tablelayout.split-table": "Q", "tablelayout.autofit": "F", "tablelayout.margins": "N", "tablelayout.sort": "SO", "tablelayout.repeat-header": "J", "tablelayout.to-text": "V",
    },
  },
};

/**
 * Office's letters for the entries of the ribbon's menus, by format, then entry (the same ids as above). An entry has one
 * letter wherever it is listed; one that is not here gets an automatic tip. PowerPoint's Align and Rotate entries stand in the
 * Arrange menu itself, so they take both letters Office's submenus need: A L is Align Left there and here.
 */
export const MENU_TIPS = {
  xlsx: {
    // Paste
    "home.paste": "P", "home.paste-values": "V", "home.paste-formulas": "F", "home.paste-formatting": "R", "home.paste-transpose": "T",
    "home.paste-formulas-number": "O", "home.paste-no-borders": "B", "home.paste-column-widths": "W", "home.paste-values-number": "A",
    "home.paste-values-source": "E", "home.paste-link": "N", "home.paste-special": "S",
    // Borders
    "home.border-bottom": "O", "home.border-top": "P", "home.border-left": "L", "home.border-right": "R", "home.border-none": "N",
    "home.border-all": "A", "home.border-outside": "S", "home.border-thick-outside": "T", "home.border-bottom-double": "B",
    "home.border-thick-bottom": "H", "home.border-top-bottom": "D", "border-line-color": "I", "border-line-style": "Y",
    // Orientation
    "home.orientation=counterclockwise": "O", "home.orientation=clockwise": "L", "home.orientation=vertical": "V",
    "home.orientation=up": "U", "home.orientation=down": "D", "home.alignment-settings": "M",
    // Merge & Center
    "home.merge-center": "C", "home.merge-across": "A", "home.merge-cells": "M", "home.unmerge": "U",
    // Conditional Formatting and its submenus
    "cf-highlight": "H", "cf-topbottom": "T", "cf-databars": "D", "cf-colorscales": "S", "cf-iconsets": "I", "cf-new-rule": "N",
    "cf-clear": "C", "home.cf-manage": "R",
    "cf-gt": "G", "cf-lt": "L", "cf-between": "B", "cf-eq": "E", "cf-text": "T", "home.cf-duplicate": "D",
    "home.cf-top10-items": "T", "home.cf-top10-percent": "P", "home.cf-bottom10-items": "B", "home.cf-bottom10-percent": "O",
    "home.cf-above-average": "A", "home.cf-below-average": "V",
    "cf-more-highlight": "M", "cf-more-topbottom": "M", "cf-more-databars": "M", "cf-more-colorscales": "M", "cf-more-iconsets": "M",
    "home.cf-clear-selection": "S", "home.cf-clear-sheet": "E",
    // Insert, Delete
    "cells.insert": "I", "cells.insert-rows": "R", "cells.insert-columns": "C", "sheet.insert": "S",
    "cells.delete": "D", "cells.delete-rows": "R", "cells.delete-columns": "C", "sheet.delete": "S",
    // Format, then Hide & Unhide
    "format.row-height": "H", "format.autofit-rows": "A", "format.column-width": "W", "format.autofit-columns": "I",
    "format.default-width": "D", "format.hide-unhide": "U", "sheet.rename": "R", "sheet.move-copy": "M", "sheet.tab-color": "T",
    "review.protect-sheet": "P", "format.lock-cell": "L", "format.cells": "E",
    "format.hide-rows": "R", "format.hide-columns": "C", "sheet.hide": "S",
    "format.unhide-rows": "O", "format.unhide-columns": "L", "sheet.unhide": "H",
    // AutoSum, Fill, Sort & Filter
    "home.autosum": "S", "home.autosum-average": "A", "home.autosum-count": "C", "home.autosum-max": "M", "home.autosum-min": "I",
    "home.fill-down": "D", "home.fill-right": "R", "home.fill-up": "U", "home.fill-left": "L", "home.fill-series": "S",
    "data.sort-asc": "S", "data.sort-desc": "O", "data.sort-custom": "U", "data.filter": "F", "data.filter-clear": "C", "data.filter-reapply": "Y",
    // Freeze Panes (its first entry is Unfreeze Panes while the sheet is frozen)
    "view.freeze-panes": "F", "view.unfreeze-panes": "F", "view.freeze-top-row": "R", "view.freeze-first-column": "C",
    // Font and Fill Color
    "color-more": "M",
  },
  pptx: {
    // Arrange
    "home.bring-to-front": "R", "home.send-to-back": "K", "home.bring-forward": "F", "home.send-backward": "B",
    "home.group": "G", "home.ungroup": "U",
    "arrange.align-left": "AL", "arrange.align-center": "AC", "arrange.align-right": "AR", "arrange.align-top": "AT",
    "arrange.align-middle": "AM", "arrange.align-bottom": "AB", "arrange.distribute-horizontal": "AH", "arrange.distribute-vertical": "AV",
    "arrange.align-to-slide": "AA", "arrange.align-to-selection": "AO",
    "arrange.rotate-right": "OR", "arrange.rotate-left": "OL", "arrange.flip-vertical": "OV", "arrange.flip-horizontal": "OH",
    "selection-pane": "P",
    // Font, Fill and Outline colours
    "color-more": "M",
  },
  docx: {},
};
/** The File menu, in every format. */
export const FILE_TIPS = { "file.new": "N", "file.open": "O", "file.save": "A", "file.print": "P", "file.pdf": "E", "file.close": "C" };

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
