// SPDX-License-Identifier: MIT
// Excel right-click / Shift+F10 / Menu-key context menus (#557), lazy: off the eager budget. Three menus: cells,
// row headers and column headers. Every row sends the same `cmd` id as its ribbon button (the Insert / Delete
// question and the clipboard read are the shellAction wrappers the ribbon already goes through) and is disabled
// when the chrome control for that id is. Row Height, Column Width, Hide and Unhide use the engine's existing
// setRowHeight / setColumnWidth edit commands, the ones a header drag sends. Excel's rule for the click: a target
// outside the selection becomes the selection first, a target inside keeps it.
import { openMenu, menuOpen } from "./ctxmenu.js";
import { markEdited } from "./ribbon/dirty.js";
import { cmdReader } from "./cmd-state.js";
import { applyChromePatch } from "./chrome-patch.js";
import { hostAction } from "./autofilter.js";

const MAX_ROW = 1_048_575;
const MAX_COL = 16_383;
const DEFAULT_ROW_PT = 15;
const DEFAULT_COL_CHARS = 8.43;
const MAX_ROW_PT = 409;
const MAX_COL_CHARS = 255;
const MDW = 7; // max digit width in px, as in xlsx-header-resize.js

const colIndex = (label) => [...label.toUpperCase()].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0) - 1;

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxCtxMenu) return;
  el._nxCtxMenu = 1;
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const inChrome = (e) => e.composedPath().some((n) => n.classList && n.classList.contains("chrome"));
  const refocus = () => (el._nxpTa || v).focus({ preventScroll: true });
  const fail = (err) => el._emitError(err);
  const sheet = () => (el.document && el.document._position && el.document._position.sheet) || 0;

  const available = (id) => {
    const c = cmdReader(el._ch)(id);
    return c.has && !c.dis;
  };
  // Like the ribbon button: a command with no control in the chrome strip is enabled, one whose control is disabled is not.
  const usable = (id) => {
    const c = cmdReader(el._ch)(id);
    return !c.has || !c.dis;
  };
  const readOnly = () => el._readonly !== false;
  const afOn = () => sr.querySelector(".xg-root")?.dataset.af === "1";
  // Excel greys a row and says why in its tooltip; so does this menu.
  const row = (label, id, ok, why, runIt) => ({ label, id, disabled: !ok, reason: ok ? "" : why, run: runIt });
  const cmd = (label, id) =>
    row(label, id, available(id), readOnly() ? "This document is open read-only." : "Not available for the current selection.", () => run(id));
  /** A sort or filter command: needs an editable document as well as an enabled control. */
  const dataCmd = (label, id, extraOk = true, extraWhy = "", noControl = false) =>
    row(
      label,
      id,
      !readOnly() && (noControl || available(id)) && extraOk,
      readOnly() ? "This document is open read-only. Open it for editing to sort or filter." : extraOk ? "Not available for the current selection." : extraWhy,
      () => run(id),
    );
  // The ribbon's Copy button is the `copy` op (it also remembers the cells for an in-app Paste); every other row is a `cmd`.
  async function run(id) {
    await (id === "home.copy" ? el.shellAction("copy") : el.shellAction("cmd", id));
    markEdited(el);
  }
  async function edit(command, args) {
    if (!el.document) return;
    await el.document.applyEdit(JSON.stringify({ command, sheet: sheet(), ...args }));
    el._tick();
    markEdited(el);
  }

  /** One applyEdit that changes the filter, with the chrome patch it answers (the ribbon's Clear / Reapply state). */
  async function filterEdit(command, args) {
    if (!el.document) return;
    const raw = await el.document.applyEdit(JSON.stringify({ command, sheet: sheet(), ...args }));
    // An empty reply is fine; a non-empty one must parse, else the rejection reaches the menu's error handler.
    const patch = raw ? JSON.parse(raw) : null;
    if (patch && el._ch) applyChromePatch(el._ch, patch);
    el._tick();
    markEdited(el);
  }
  /** The filter column under the cursor cell (`colId`, header text, whether it is filtered), or null with no filter there. */
  async function filterColumn() {
    if (!afOn()) return null;
    const d = await hostAction(el, "host-autofilter-menu", "cell");
    return d && d.colId !== undefined ? d : null;
  }

  /** Whole rows (`kind` "row") or columns ("col") the selection covers, ascending. */
  function selectedLines(kind) {
    const re = kind === "col" ? /^([A-Za-z]+):([A-Za-z]+)$/ : /^(\d+):(\d+)$/;
    const out = new Set();
    for (const ref of el._nxGridSel.getRangeRefs()) {
      const m = re.exec(ref);
      if (!m) continue;
      const a = kind === "col" ? colIndex(m[1]) : +m[1] - 1;
      const b = kind === "col" ? colIndex(m[2]) : +m[2] - 1;
      for (let i = Math.min(a, b); i <= Math.max(a, b) && out.size < (kind === "col" ? MAX_COL : MAX_ROW) + 1; i++) out.add(i);
    }
    return [...out].sort((x, y) => x - y);
  }
  /** Lines inside the selection that paint no header: hidden by a zero size. Only what the grid has drawn can be told. */
  function hiddenLines(kind, lines) {
    const drawn = [...sr.querySelectorAll(kind === "col" ? ".xg-hdr-col .xg-hd" : ".xg-hdr-row .xg-hd")].map((h) => Number(h.dataset.index));
    if (!drawn.length) return [];
    const lo = Math.min(...drawn);
    const hi = Math.max(...drawn);
    const seen = new Set(drawn);
    return lines.filter((i) => i > lo && i < hi && !seen.has(i));
  }
  /** Size of the first selected line on screen, in the unit the dialog asks for (points for rows, characters for columns). */
  function currentSize(kind, index) {
    const h = sr.querySelector(`${kind === "col" ? ".xg-hdr-col" : ".xg-hdr-row"} .xg-hd[data-index="${index}"]`);
    const zoom = ((el.document._position && el.document._position.zoom) || 100) / 100;
    if (!h) return kind === "col" ? DEFAULT_COL_CHARS : DEFAULT_ROW_PT;
    const r = h.getBoundingClientRect();
    return Math.round((kind === "col" ? r.width / zoom / MDW : (r.height / zoom) * 0.75) * 100) / 100;
  }
  /** Row Height / Column Width: ask for a number, then size every selected line in one edit (one undo step). */
  async function resize(kind) {
    const lines = selectedLines(kind);
    if (!lines.length || !el._nxModal) return;
    const col = kind === "col";
    const title = col ? "Column Width" : "Row Height";
    let input;
    const answer = await el._nxModal(
      title,
      () => {
        const f = document.createElement("label");
        f.className = "nx-cs-body";
        f.append(document.createTextNode(col ? "Column width (characters):" : "Row height (points):"));
        input = document.createElement("input");
        input.type = "number";
        input.min = "0";
        input.step = "any";
        input.value = String(currentSize(kind, lines[0]));
        input.dataset.testid = "ctx-size-input";
        input.setAttribute("aria-label", title);
        f.appendChild(input);
        return f;
      },
      [["OK", () => input.value, true], ["Cancel", null]],
      "dialog",
    );
    if (answer === null) return;
    const n = Number(answer);
    const max = col ? MAX_COL_CHARS : MAX_ROW_PT;
    if (answer.trim() === "" || !Number.isFinite(n) || n < 0 || n > max) {
      throw new RangeError(`${title} must be a number from 0 to ${max}.`);
    }
    await sizeLines(kind, lines, n);
  }
  const sizeLines = (kind, lines, size) =>
    kind === "col" ? edit("setColumnWidth", { cols: lines, width: size }) : edit("setRowHeight", { rows: lines, height: size });
  async function unhide(kind) {
    const lines = hiddenLines(kind, selectedLines(kind));
    if (lines.length) await sizeLines(kind, lines, kind === "col" ? DEFAULT_COL_CHARS : DEFAULT_ROW_PT);
  }

  /** The dialogs and popups of the last rows load with the first use: `call` gets the module. */
  const asDialog = (call) => () => import("./xlsx-cell-menu-dialogs.js").then((m) => call(m));
  /** Paste Special…: enabled while the editor holds copied cells, as Excel's is while its clipboard does. */
  const pasteSpecial = () => ({
    ...row(
      "Paste Special…",
      "home.paste-special",
      !readOnly() && !!(el._nxpHoldsCells && el._nxpHoldsCells()),
      readOnly() ? "This document is open read-only." : "There is nothing to paste. Copy cells first.",
      () => run("home.paste-special"),
    ),
    shortcut: "Ctrl+Alt+V",
  });
  /**
   * Excel's last group: Format Cells…, Pick From Drop-down List…, Define Name…, then the link rows. A cell with a link
   * shows Edit Link…, Open Link and Remove Link in place of Link….
   */
  function tailItems(link) {
    const why = readOnly() ? "This document is open read-only." : "Not available for the current selection.";
    const write = (label, id, call, shortcut) => ({
      ...row(label, id, !readOnly(), why, asDialog(call)),
      ...(shortcut ? { shortcut } : {}),
    });
    const links = link
      ? [
          write("Edit Link…", "link-edit", (m) => m.openLinkDialog(el), "Ctrl+K"),
          write("Open Link", "link-open", (m) => m.openLink(el, link)),
          write("Remove Link", "link-remove", (m) => m.removeLink(el)),
        ]
      : [write("Link…", "link-insert", (m) => m.openLinkDialog(el), "Ctrl+K")];
    return [
      {
        ...row("Format Cells…", "format.cells", !readOnly() && usable("format.cells"), readOnly() ? "This document is open read-only." : "Not available for the current selection.", () => run("format.cells")),
        shortcut: "Ctrl+1",
      },
      write("Pick From Drop-down List…", "pick-list", (m) => m.openPickList(el), "Alt+Down"),
      write("Define Name…", "define-name", (m) => m.openDefineName(el)),
      "-",
      ...links,
    ];
  }

  /** What the active cell's red mark stands for: "note", "comment", or "" without one. */
  function activeMark() {
    const box = el._nxGridSel && el._nxGridSel.activeBox();
    if (!box) return "";
    const cell = sr.elementsFromPoint(box.left + 3, box.top + 3).find((n) => n.dataset && /^cell-/.test(n.dataset.testid || ""));
    if (!cell || !cell.querySelector(".xg-cm")) return "";
    return el._nxCommentCells && el._nxCommentCells.has(cell.dataset.testid.slice(5)) ? "comment" : "note";
  }

  function cellItems(fc, link) {
    const sort = [
      dataCmd("Sort A to Z", "data.sort-asc"),
      dataCmd("Sort Z to A", "data.sort-desc"),
      // Excel's "Put Selected Cell Color On Top" is not offered: the engine has no sort by cell fill.
      dataCmd("Custom Sort…", "data.sort-custom"),
    ];
    const noCol = "The selected cell is not in a filtered column.";
    const clearLabel = fc && fc.headerText ? `Clear Filter From "${fc.headerText}"` : fc ? `Clear Filter From Column ${fc.colLabel}` : "Clear Filter From Column";
    const filter = [
      // No ribbon button of its own: it is enabled exactly when the Filter button is.
      dataCmd(
        "Filter by Selected Cell's Value",
        "data.filter-cell-value",
        available("data.filter") && (!afOn() || !!fc),
        available("data.filter") ? noCol : "Not available for the current selection.",
        true,
      ),
      row(clearLabel, "filter-clear-col", !readOnly() && !!fc && fc.isFiltered, readOnly() ? "This document is open read-only." : fc ? "No filter is applied to this column." : noCol, () =>
        filterEdit("applyColumnFilter", { colId: fc.colId, clear: true }),
      ),
      dataCmd("Reapply", "data.filter-reapply", afOn(), "The sheet has no filter to reapply."),
    ];
    const chart = (label, id) =>
      row(label, id, !readOnly() && usable(id), readOnly() ? "This document is open read-only." : "Not available for the current selection.", () => run(id));
    const charts = [
      chart("Column Chart", "insert.chart-column"),
      chart("Bar Chart", "insert.chart-bar"),
      chart("Line Chart", "insert.chart-line"),
      chart("Pie Chart", "insert.chart-pie"),
    ];
    // The rows are Excel's: New Comment and Insert Note on a bare cell, the rows of the note or of the comment it has.
    const note = (label, id) => chart(label, id);
    // The comments pane is the full ribbon's.
    const comment = (label) =>
      row(label, "review.new-comment", !readOnly() && !!el._xcmDraft, readOnly() ? "This document is open read-only." : "Comments need the full ribbon.", () => run("review.new-comment"));
    const mark = activeMark();
    const notes =
      mark === "note"
        ? [note("Edit Note", "review.edit-note"), note("Delete Note", "review.delete-note"), note("Show/Hide Note", "review.toggle-note")]
        : mark === "comment"
          ? [comment("Reply to Comment"), note("Delete Comment", "review.delete-note")]
          : [comment("New Comment"), note("Insert Note", "review.new-note")];
    // Excel's order: Filter, Sort, then the cell-level rows. Insert Chart is this editor's own row (before Format Cells).
    return [
      "-",
      { label: "Filter", id: "filter", sub: filter },
      { label: "Sort", id: "sort", sub: sort },
      { label: "Insert Chart", id: "chart", disabled: charts.every((c) => c.disabled), reason: charts[0].reason, sub: charts },
      ...notes,
      "-",
      ...tailItems(link),
    ];
  }

  function items(kind, fc, link) {
    const withKey = (r, shortcut) => ({ ...r, shortcut });
    const clip = [
      withKey(cmd("Cut", "home.cut"), "Ctrl+X"),
      withKey(cmd("Copy", "home.copy"), "Ctrl+C"),
      withKey(cmd("Paste", "home.paste"), "Ctrl+V"),
    ];
    if (kind === "row" || kind === "col") {
      const rows = kind === "row";
      const lines = selectedLines(kind);
      const hidden = hiddenLines(kind, lines).length > 0;
      return [
        ...clip,
        "-",
        cmd("Insert", rows ? "cells.insert-rows" : "cells.insert-columns"),
        cmd("Delete", rows ? "cells.delete-rows" : "cells.delete-columns"),
        cmd("Clear Contents", "home.clear-contents"),
        "-",
        { label: rows ? "Row Height…" : "Column Width…", id: "size", run: () => resize(kind) },
        { label: "Hide", id: "hide", run: () => sizeLines(kind, lines, 0) },
        { label: "Unhide", id: "unhide", disabled: !hidden, run: () => unhide(kind) },
      ];
    }
    return [...clip, pasteSpecial(), "-", cmd("Insert…", "cells.insert"), cmd("Delete…", "cells.delete"), cmd("Clear Contents", "home.clear-contents"), ...cellItems(fc, link)];
  }
  /** The link on the active cell (`{address?, location?, tooltip?}`), or null. */
  async function linkOfCell() {
    const d = await hostAction(el, "host-link");
    return d && d.link ? d.link : null;
  }
  const open = async (kind, x, y) => {
    const fc = kind === "cell" ? await filterColumn() : null;
    const link = kind === "cell" ? await linkOfCell() : null;
    return openMenu({
      root: sr,
      x,
      y,
      label: kind === "row" ? "Row" : kind === "col" ? "Column" : "Cell",
      area: kindOf(kind),
      items: items(kind, fc, link),
      fallback: refocus,
      onError: fail,
    });
  };
  const kindOf = (area) => (area === "row" || area === "col" ? area : "cell");

  /** Shift+F10 / Menu key / a contextmenu event the keyboard raised: at the active cell, for what is selected. */
  function openAtSelection() {
    const box = el._nxGridSel.activeBox() || v.getBoundingClientRect();
    const kind = el._nxGridSel.kind();
    open(kindOf(kind), box.left + 8, box.bottom).catch(fail);
  }

  el.addEventListener("contextmenu", (e) => {
    if (e.defaultPrevented || el.getAttribute("contextmenu") === "browser" || !e.composedPath().includes(v) || inChrome(e) || editing() || !el._nxGridSel) return;
    if (e.button !== 2) {
      // The keyboard's own contextmenu event, after our Shift+F10 handler already opened the menu, is not asked twice.
      e.preventDefault();
      if (!menuOpen(sr)) openAtSelection();
      return;
    }
    e.preventDefault();
    const { clientX: x, clientY: y } = e;
    el._nxGridSel
      .contextTarget(x, y)
      .then((t) => t && open(kindOf(t.area), x, y))
      .catch(fail);
  });
  el.addEventListener(
    "keydown",
    (e) => {
      const key = e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey);
      if (!key || e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented || el.getAttribute("contextmenu") === "browser" || inChrome(e) || editing() || !el._nxGridSel) return;
      if (e.composedPath().some((n) => n.getAttribute && n.getAttribute("role") === "menu")) return;
      e.preventDefault();
      e.stopPropagation();
      openAtSelection();
    },
    true,
  );
}
