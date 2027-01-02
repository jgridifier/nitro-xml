// SPDX-License-Identifier: MIT
// Office-style frame (title bar, tabs, ribbon, panes, status bar) around a Nitro viewer element.
// Loaded by dynamic import() from the demo host; lives under loader/lazy/ so it never counts
// toward the first-load budget. Every button calls the element's existing shellAction(op, arg);
// enabled/pressed/readout state is mirrored from the Rust chrome (host._ch), which stays the
// single source of truth. The frame hides the Rust toolbar/tab strip with injected shadow CSS;
// nothing in the element's default mode changes.
import { attachTestIds } from "../testids.js";
import { applyTheme } from "../theme.js";
import { hostRead } from "../s.js";
import { attachDialogFrame, DIALOG_CSS } from "./dialog-frame.js";
import { ICONS } from "./icons.js";
import { CANVAS_CSS, CSS, DESK_CSS, SHADOW_CSS } from "./style.js";
import { COLLAPSE_CSS, getRibbonCollapsed, setRibbonCollapsed } from "./collapse.js";
import { FIT_CSS, attachRibbonFit } from "./fit.js";
import { CF_PRESETS, CONTEXT_TABS, QAT, officeCommandHidden, tabsFor } from "./commands.js";
import { trackDirty } from "./dirty.js";
import { createThumbs } from "./thumbs.js";
import { createPainter } from "./painter.js";
import { attachThumbDrag } from "./thumb-drag.js";
import { attachLiveThumbs } from "./thumb-live.js";
import { attachThumbMenu } from "./thumb-menu.js";
import { attachThumbSelect } from "./thumb-select.js";
import { armPlacement } from "./place.js";
import { openCfDialog } from "./cf-dialog.js";
import { attachFontBoxes } from "./font-box.js";
import { attachSizeBoxes } from "./size-box.js";
import { attachColorPickers } from "./color-menu.js";
import { XLSX_SPEC } from "./color-spec-xlsx.js";
import { DOCX_SPEC } from "./color-spec-docx.js";
import { attachLayoutGallery } from "./layout-gallery.js";
import { attachTableGallery } from "./table-gallery.js";
import { attachShapeGallery } from "./shape-gallery.js";
import { attachTablePicker } from "./table-picker.js";
import { attachFontList } from "./font-list.js";
import { fontNamesFor } from "../font-names.js";
import { attachSheetTabs } from "./sheet-tabs.js";
import { attachKeyTips } from "./keytips.js";
import { cmdReader, ready } from "../cmd-state.js";
import { focused, fromFrame, markRoot } from "../frame-scope.js";
import { bigLabel, setFace } from "./big-label.js";
import { mountHostButtons } from "./host-buttons.js";
import { markCurrentStyle, moreStyles, previewStyles, quickStyleRows, readQuickStyles } from "./gallery.js";

/** File menu entries by the command id a host hides (`el.ribbon.hide`). */
const FILE_ID = { new: "file.new", open: "file.open", save: "file.save", print: "file.print", pdf: "file.export-pdf" };
const APPS = {
  xlsx: { name: "Excel", tile: "X", unit: "Sheet", noun: "workbook", ext: ".xlsx,.xlsm,.xltx,.xltm" },
  docx: { name: "Word", tile: "W", unit: "Page", noun: "document", ext: ".docx,.docm,.dotx,.dotm" },
  pptx: { name: "PowerPoint", tile: "P", unit: "Slide", noun: "presentation", ext: ".pptx,.pptm,.potx,.potm" },
};
export const APP_INFO = APPS;

const svg = (i) => `<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">${ICONS[i] || ""}</svg>`;
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");
const plain = (t) => t.replace(/ \(.*/, "");

/** Persisted/system preference when the host passes no theme: `dark` or the familiar `office` skin. */
export function getTheme() {
  try {
    const t = localStorage.getItem("nitro-theme");
    if (t === "dark" || t === "office") return t;
  } catch {
    /* best-effort: storage blocked or full; fall through to the system preference */
  }
  return matchMedia && matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "office";
}
export function setTheme(t) {
  document.documentElement.dataset.theme = t === "dark" ? "dark" : "light";
  try {
    localStorage.setItem("nitro-theme", t === "dark" ? "dark" : "office");
  } catch {
    /* best-effort: the theme still applies for this page, it just is not remembered */
  }
  document.querySelectorAll(".ox").forEach((o) => applyTheme(o, t));
}

/**
 * @param {{ container: HTMLElement, el: HTMLElement, format: 'xlsx'|'docx'|'pptx', chrome?: boolean,
 *   mode: 'full'|'embedded'|'view', links?: [string,string][], onMode: (m:string)=>void,
 *   theme?: 'office'|'quiet'|'dark'|Record<string,string>|null (docs/theme.md; default: saved/system light|dark; null: the page's CSS tokens),
 *   onFile: (f:File)=>void, onSample?: ()=>void, onClose?: ()=>void, edit?: boolean, hosted?: boolean, surface?: HTMLElement,
 *   allow?: (id:string)=>boolean }} o
 *   edit: the element is writable and the format's editor is wired to the handle (xlsx today).
 *   onMode, onSample, onClose: leave one out and the entry that calls it is not there.
 *   hosted: the element draws this frame itself (`mode="full"`, office-frame.js): `surface` is the box that shows its document,
 *   and the page around it is the host's, so nothing here touches the page: no theme switch, no leave-page prompt, no
 *   whole-page shortcuts. `allow(id)` is asked before Open and New replace the document.
 */
export function mountOffice(o) {
  // The host brings the frame: the one the element may have drawn itself makes room for it.
  if (!o.hosted && o.el._officeFrame) o.el._officeFrame.destroy();
  // Ends with destroy(): the element can outlive this frame (a mode or read-only change mounts another).
  const life = new AbortController();
  const { signal } = life;
  const onEl = (type, fn) => o.el.addEventListener(type, fn, { signal });
  const allow = (id) => !o.allow || o.allow(id);
  // `el.ribbon.hide` and `configureCommands` take built-in commands off the frame an element draws itself; read once per sync.
  let hostHidden = new Set();
  let hostOff = new Set();
  const readHostCommands = () => {
    if (!o.hosted) return;
    hostHidden = o.el._rbHide ? o.el._rbHide() : hostHidden;
    hostOff = (o.el._ext && o.el._ext.dis) || hostOff;
  };
  const named = (set, id) => !!id && set.size > 0 && (set.has(id) || set.has(id.split("=")[0]));
  const app = APPS[o.format];
  const full = o.chrome !== false;
  const edit = !!o.edit;
  let reviewView = "all";
  let reviewCount = 0;
  let reviewDoc = null;
  const tabsSpec = tabsFor(o.format, app.unit, edit);
  // Undo and Redo are split buttons in a spreadsheet and a deck: the arrow lists the steps (undo-list.js). PowerPoint's Redo
  // has no list on Windows, so only Excel gets one for Redo. The arrow follows its button's enabled state (`c`).
  const stepLists = edit && full && (o.format === "xlsx" || o.format === "pptx");
  const qat = (edit && full ? QAT : [])
    .flatMap((x) => (stepLists && (x.c === "edit.undo" || (x.c === "edit.redo" && o.format === "xlsx")) ? [x, { c: x.c, i: "chevDown", l: x.l + " options", t: `${x.l} list: pick how many steps`, tid: x.c + "-options", uh: x.c === "edit.undo" ? "undo" : "redo" }] : [x]))
    .map((x, i) => ({ ...x, k: "q:" + i }));
  /** @type {Map<string, any>} control by key */
  const byKey = new Map();
  for (const x of qat) byKey.set(x.k, x);
  for (const groups of Object.values(tabsSpec))
    for (const g of groups)
      for (const x of [...g.big, ...g.rows.flat()])
        if (!x.r) {
          // A menu entry can open a submenu of its own (Format > Hide & Unhide): every level is looked up by key.
          const reg = (y) => (byKey.set(y.k, y), (y.m || []).forEach(reg));
          reg(x);
        }
  const root = document.createElement("div");
  root.className = "ox";
  root.dataset.app = o.format;
  // In a frame the host mounted, the document's events pass through `.ox` too, and the ribbon's never reach the element.
  if (o.hosted) markRoot(root);
  const base = o.theme === null ? null : (o.theme ?? getTheme());
  applyTheme(root, base);
  const style = document.createElement("style");
  style.textContent = CSS + COLLAPSE_CSS + FIT_CSS + DIALOG_CSS;

  const testId = (x) => "ribbon-command-" + (x.tid || x.c || x.o || x.l.toLowerCase().replace(/[^a-z0-9]+/g, "-"));
  const lbl = (x) => esc(plain(x.t || x.l));
  const tabButton = (n, first) =>
    `<button type="button" role="tab" id="ox-t-${n.replace(/\s+/g, "-")}" aria-controls="ox-p" aria-selected="${first}" tabindex="${first ? 0 : -1}" data-t="${n}"${CONTEXT_TABS[n] ? ` data-ctx="${CONTEXT_TABS[n]}"` : ""}>${n}</button>`;
  /** A large button with a name of its own, drawn on two lines (big-label.js). */
  const big = (x, size) => size.startsWith("lg") && !x.arr && !x.gal && !x.cb && x.sp !== "arrow";
  const btn = (x, size) =>
    `<button type="button" class="rb ${size}${x.m || x.sp === "arrow" ? " dd" : ""}${x.wide ? " wide" : ""}${x.cls ? " " + x.cls : ""}${x.cb ? " cb" : ""}${x.gal ? " gal g-" + x.gal : ""}${x.lbl ? " lbl" : ""}${x.arr ? " arr" : ""}" tabindex="-1" aria-label="${lbl(x)}" title="${esc(x.t || x.l)}" data-testid="${esc(testId(x))}" data-k="${x.k}"${x.sp ? ` data-sp="${x.sp}" data-pick="${x.pick}"` : ""}${x.p ? ' aria-pressed="false"' : ""}${x.cb ? ' role="checkbox" aria-checked="true"' : ""}${x.m || x.sp === "arrow" ? ' aria-haspopup="menu" aria-expanded="false"' : ""}>${x.cb ? '<i class="cbx" aria-hidden="true"></i>' : x.gal || x.arr ? "" : svg(x.i)}${x.sp === "main" ? '<i class="cpsw" aria-hidden="true"></i>' : ""}${big(x, size) ? bigLabel(x.l, x.m ? svg("chevDown") : "") : `${(x.wide || x.gal || x.m || x.cb || x.lbl) && x.sp !== "arrow" && !x.arr ? `<span>${esc(x.l)}</span>` : ""}${x.m && x.sp !== "arrow" ? svg("chevDown") : ""}`}</button>`;
  // PowerPoint's font name / size: a typed value and a list, both bound to one command (font-box.js).
  const boxHtml = (x) =>
    `<span class="fb ${x.box}"><input type="text" class="rb fbi" role="combobox" aria-haspopup="menu" aria-expanded="false" aria-autocomplete="none" autocomplete="off" spellcheck="false" tabindex="-1" data-box="${x.box}" aria-label="${lbl(x)}" title="${esc(x.t)}" data-testid="${esc(testId(x))}" data-k="${x.k}" /><button type="button" class="rb sm dd fba" tabindex="-1" aria-label="${esc(x.lt)}" title="${esc(x.lt)}" aria-haspopup="menu" aria-expanded="false" data-testid="${esc(testId(x))}-options" data-k="${x.k}">${svg("chevDown")}</button></span>`;
  // Shape Format's Height, Width and Rotation: a labelled number box with spinner buttons (size-box.js).
  const sizeBoxHtml = (x) =>
    `<span class="fb szw ${x.sz}"><span class="szl" aria-hidden="true">${esc(x.l)}:</span><input type="text" class="rb szi${x.txt ? " tx" : ""}" ${x.txt ? "" : 'inputmode="decimal" '}autocomplete="off" spellcheck="false" tabindex="-1" data-sz="${x.sz}" aria-label="${lbl(x)}" title="${esc(x.t)}" data-testid="${esc(testId(x))}" data-k="${x.k}" />${x.txt ? "" : `<span class="szs"><button type="button" class="szb" tabindex="-1" data-sz="${x.sz}" data-dir="1" aria-label="Increase ${lbl(x)}" title="Increase ${lbl(x)}" data-testid="${esc(testId(x))}-up">${svg("chevUp")}</button><button type="button" class="szb" tabindex="-1" data-sz="${x.sz}" data-dir="-1" aria-label="Decrease ${lbl(x)}" title="Decrease ${lbl(x)}" data-testid="${esc(testId(x))}-down">${svg("chevDown")}</button></span>`}</span>`;
  // A colour split button is two controls drawn as one (color-menu.js): the face and its arrow.
  const rowHtml = (r) =>
    r
      .map((x, i) => (x.sz ? sizeBoxHtml(x) : x.box ? boxHtml(x) : x.sp === "arrow" ? "" : x.sp === "main" ? `<span class="cps">${btn(x, "sm")}${btn(r[i + 1], "sm")}</span>` : btn(x, "sm")))
      .join("");
  /** The picture of a folded group: its first large button's, or its first control's. */
  const groupIcon = (g) => g.i || g.big.find((x) => x.i)?.i || g.rows.flat().find((x) => x.i)?.i || "more";
  const panel = (name) =>
    tabsSpec[name]
      .map(
        (g) =>
          `<div class="rg${g.cmp ? " cmp" : ""}" role="group" aria-label="${esc(g.g)}"${g.co === undefined ? "" : ` data-co="${g.co}"`}><button type="button" class="rgc" aria-haspopup="true" aria-expanded="false" aria-label="${esc(g.g)}">${svg(groupIcon(g))}${bigLabel(g.g, svg("chevDown"))}</button><div class="rr">${g.big
            .map((x, i, all) =>
              x.r ? `<span class="rd" data-r="${x.r}" role="status"></span>` : x.cls === "split-arrow" ? "" : all[i + 1]?.cls === "split-arrow" ? `<div class="spl">${btn(x, "lg split-main")}${btn(all[i + 1], "lg split-arrow")}</div>` : btn(x, "lg"),
            )
            .join("")}${g.rows.length ? `<div class="col2">${g.rows.map((r) => `<div class="r1">${rowHtml(r)}</div>`).join("")}</div>` : ""}</div><div class="gl" aria-hidden="true">${esc(g.g)}</div></div>`,
      )
      .join("");
  const links = (o.links || []).map(([h, t]) => `<a href="${esc(h)}">${esc(t)}</a>`).join("");
  const seg = (m, l) => `<button type="button" data-mode="${m}" aria-pressed="${o.mode === m}" title="${l} toolbar mode">${l}</button>`;
  root.innerHTML = `${links ? `<nav class="demo" aria-label="Demo links">${links}</nav>` : ""}
<header class="tb" role="${o.hosted ? "group" : "banner"}"${o.hosted ? ` aria-label="${esc(app.name)} title bar"` : ""}>
  <span class="tile" aria-hidden="true">${app.tile}</span>
  <button type="button" class="ib" data-q="open" aria-label="Open file" title="Open file">${svg("open")}</button>
  <span class="sep" aria-hidden="true"></span>
  ${edit ? `<div class="qat" role="toolbar" aria-label="Quick access">${qat.map((x) => `<button type="button" class="ib${x.uh ? " uha" : ""}" data-testid="${esc(testId(x))}" data-k="${x.k}" aria-label="${lbl(x)}" title="${esc(x.t)}"${x.uh ? ` data-uh="${x.uh}" aria-haspopup="menu" aria-expanded="false"` : ""}>${svg(x.i)}</button>`).join("")}</div><span class="sep" aria-hidden="true"></span>` : ""}
  <div class="doc"><h1 data-doc${o.hosted ? ' aria-level="2"' : ""}>${esc(app.name)}</h1><i data-state aria-live="polite"></i></div>
  ${full ? `<span class="srch"><label class="sr" style="position:absolute;width:1px;height:1px;overflow:hidden" for="ox-q">Search in document</label>${svg("find")}<input id="ox-q" type="search" autocomplete="off" placeholder="Search this ${app.noun}" aria-label="Search in document" /></span>` : `<span class="grow"></span>`}
  ${o.onMode ? `<div class="seg" role="group" aria-label="Toolbar mode">${seg("full", "Full")}${seg("embedded", "Embedded")}${seg("view", "View")}</div>` : ""}
  ${o.hosted ? "" : `<button type="button" class="ib" data-q="theme" aria-label="Toggle dark theme" title="Toggle light / dark theme">${svg("moon")}</button>`}
</header>
${
  full
    ? `<div role="region" aria-label="Ribbon" class="rib"><div class="tabs"><button type="button" class="file" aria-haspopup="menu" aria-expanded="false">File</button>
<div role="tablist" aria-label="Ribbon tabs" style="display:flex">${Object.keys(tabsSpec)
        .filter((n) => !CONTEXT_TABS[n])
        .map((n, i) => tabButton(n, i === 0))
        .join("")}</div><span class="grow"></span></div>
<div class="fm" role="menu" hidden aria-label="File">
  ${edit && o.format === "xlsx" ? `<button type="button" role="menuitem" data-f="new" data-testid="file-new">${svg("table")}New workbook<small>Start with an empty workbook</small></button>` : ""}
  <button type="button" role="menuitem" data-f="open">${svg("open")}Open…<small>Browse for a ${app.ext.split(",")[0]} file on your device</small></button>
  ${o.onSample ? `<button type="button" role="menuitem" data-f="sample">${svg("sample")}Open sample ${app.noun}<small>Load the built-in example ${app.noun}</small></button>` : ""}
  ${edit ? `<button type="button" role="menuitem" data-f="save">${svg("save")}Save a copy<small>Download a copy to your device</small></button>` : ""}
  <button type="button" role="menuitem" data-f="print">${svg("print")}Print…<small>Open the print dialog (Ctrl+P)</small></button>
  <button type="button" role="menuitem" data-f="pdf">${svg("pdf")}Export › Save as PDF…<small>Open the print dialog and choose “Save as PDF”</small></button>
  ${o.onClose ? `<button type="button" role="menuitem" data-f="close">${svg("close")}Close<small>Close this file</small></button>` : ""}
</div>
<div class="dm" role="menu" hidden></div>
<div class="rbn" id="ox-p" role="tabpanel" aria-labelledby="ox-t-Home"><div class="rbn-in" role="toolbar" aria-labelledby="ox-t-Home" style="display:contents"></div></div><button type="button" class="col" aria-label="Collapse the ribbon" aria-expanded="true" title="Collapse the ribbon">${svg("chevUp")}</button></div>`
    : ""
}
<div class="body" role="${o.hosted ? "group" : "main"}" aria-label="${esc(app.name)} document">
  ${o.format === "pptx" && full ? `<aside class="pane" aria-label="Slide thumbnails"><div class="pl" role="listbox" aria-label="Slides"><div class="sk" aria-hidden="true"><i></i></div><div class="sk" aria-hidden="true"><i></i></div><div class="sk" aria-hidden="true"><i></i></div></div></aside><div class="prs" role="separator" aria-orientation="vertical" aria-label="Resize slide thumbnails" aria-valuemin="120" aria-valuemax="420" aria-valuenow="176" tabindex="0"></div>` : ""}
  ${o.format === "docx" && full ? `<aside class="nav-pane" aria-label="Navigation" hidden></aside>` : ""}
  <div class="stage"><div class="over" hidden></div>${o.format === "pptx" && full ? `<div class="cm-marks"></div>` : ""}</div>
  ${o.format === "docx" && full ? `<aside class="rev-pane" aria-label="Reviewing Pane" hidden></aside><aside class="cm-pane" aria-label="Comments" hidden></aside>` : ""}
  ${o.format === "pptx" && full ? `<aside class="sel-pane" aria-label="Selection" hidden></aside><aside class="sel-pane anim-pane" aria-label="Animation Pane" hidden></aside>${edit ? `<aside class="sel-pane fmt-pane" aria-label="Format Shape" data-testid="format-pane" hidden></aside>` : ""}<aside class="cm-pane" aria-label="Comments" hidden></aside>` : ""}
  ${o.format === "xlsx" && full && edit ? `<aside class="sel-pane pv-pane" aria-label="PivotTable Fields" data-testid="pivot-pane" hidden></aside>` : ""}
  ${o.format === "xlsx" && full ? `<aside class="cm-pane" aria-label="Comments" hidden></aside>` : ""}
</div>
<div class="foot" role="region" aria-label="Status">
${o.format === "xlsx" && full ? `<div class="shbar" hidden><span class="vh" role="status" data-sheet-live></span><button type="button" class="sn" data-sc="-1" aria-label="Scroll sheet tabs left" title="Scroll sheet tabs left" hidden>${svg("chevL")}</button><div class="sheets" role="tablist" aria-label="Sheets"></div>${edit ? `<button type="button" class="sa" data-sa="add" aria-label="New sheet" title="New sheet (Shift+F11)">${svg("plus")}</button>` : ""}<button type="button" class="sn" data-sc="1" aria-label="Scroll sheet tabs right" title="Scroll sheet tabs right" hidden>${svg("chevR")}</button></div>` : ""}
${
  full
    ? `<div class="sb">${o.format === "xlsx" && edit ? `<span data-status-mode role="status" aria-live="polite" aria-atomic="true">Ready</span>` : ""}<span data-pos></span>${o.format === "docx" ? `<button type="button" class="wc" data-wc hidden aria-label="Word count"></button>` : ""}<span data-find></span><span data-track></span><span class="grow"></span>
${o.format === "xlsx" ? `<span data-af-found role="status" hidden></span><span data-pivot-hint role="status" hidden></span><span data-calc role="status" hidden></span><span data-sel-stats hidden></span>` : ""}
${o.format === "docx" ? `<button type="button" class="spst" data-spell-status hidden title="Spelling: next issue (F7)"></button>` : ""}
${o.format === "pptx" ? `<button type="button" class="nb" data-nts data-testid="status-notes" aria-pressed="false" disabled title="Show or hide the speaker notes pane">${svg("notes")}Notes</button>` : ""}
${o.format === "pptx" ? `<span class="vb" role="group" aria-label="Views"><button type="button" class="ib" data-sv="normal" aria-pressed="true" aria-label="Normal view" title="Normal view">${svg("normalView")}</button><button type="button" class="ib" data-sv="sorter" aria-pressed="false" aria-label="Slide Sorter view" title="Slide Sorter view">${svg("sorter")}</button><button type="button" class="ib" data-sv="show" aria-label="Slide Show from current slide" title="Slide Show from current slide (Shift+F5)" disabled>${svg("slideShowCurrent")}</button></span><span class="vh" role="status" aria-live="polite" data-zlive></span>` : ""}
<span class="zr"><button type="button" class="ib" data-z="zoom-out" aria-label="Zoom out" title="Zoom out">${svg("zoomOut")}</button>
<input type="range" min="10" max="400" step="${o.format === "pptx" ? 1 : 10}" value="100" aria-label="Zoom" />
<button type="button" class="ib" data-z="zoom-in" aria-label="Zoom in" title="Zoom in">${svg("zoomIn")}</button>
<button type="button" class="zl" data-z="reset" aria-label="Reset zoom to 100%" title="Reset zoom to 100%">100%</button>${o.format === "pptx" ? `<button type="button" class="ib" data-z="fit" data-fit aria-pressed="true" aria-label="Fit slide to window" title="Fit slide to window">${svg("fitPage")}</button>` : ""}</span></div>`
    : ""
}
</div>`;
  o.container.replaceChildren(style, root);
  attachTestIds(root, o.format);
  const $ = (s) => root.querySelector(s);
  const $$ = (s) => [...root.querySelectorAll(s)];
  const stage = $(".stage");
  stage.prepend(o.surface || o.el);

  if (o.format === "docx" && full) {
    import("../docx-word-count.js")
      .then((m) => signal.aborted || m.attach(o.el, root))
      .catch((e) => console.error("nitro-xml: word count failed to load", e));
  }

  const host = () => o.el;
  // Ribbon buttons never take focus from a pointer press (pointerdown is cancelled below), which leaves it on
  // <body> where Ctrl+S and friends go nowhere; hand it back to the document after a pointer click (#771, #611).
  // Keyboard activation (detail 0) keeps focus on the control the user is driving.
  const back = (e) => e.detail > 0 && (host()._v || host()).focus({ preventScroll: true });
  // A tab activation lands after a worker round trip, and the strip only shows it then. Sheet-bar edits wait on
  // the latest one (`settled`), so `+` inserts beside the sheet the user picked (#684).
  let sheetPick = Promise.resolve();
  const act = (op, arg) => {
    const p = actNow(op, arg);
    // A failed activation is reported to its own caller; here it only has to have settled.
    if (op === "sheet") sheetPick = p.then(() => {}, () => {});
    return p;
  };
  const actNow = async (op, arg) => {
    const el = host();
    if (!el.shellAction) return;
    // pptx zoom speaks true percent and zooms around the viewport centre (lazy/pptx-zoom.js).
    if (o.format === "pptx" && /^zoom-(in|out|set|fit)$/.test(op)) {
      if (pz) return op === "zoom-fit" ? pz.fit() : op === "zoom-set" ? pz.set(Number(arg)) : pz.step(op === "zoom-in" ? 1 : -1);
      if (op === "zoom-fit") [op, arg] = ["zoom-set", "100"];
    }
    // Docx zoom keeps the viewport centre fixed: content height scales with zoom, so the
    // centre's fractional position in the scroll height survives the repaint.
    const sc = el.localName === "nitro-docx" && op.startsWith("zoom-") ? el._r : null;
    const frac = sc && sc.scrollHeight > 0 ? (sc.scrollTop + sc.clientHeight / 2) / sc.scrollHeight : null;
    // Rail with several slides selected: Delete, Duplicate and Hide Slide act on the whole set, as one undo step.
    if (op === "cmd" && rail) {
      if (/^edit\.(undo|redo)(-n:\d+)?$/.test(arg)) rail.clear();
      else {
        const multi = rail.command(arg);
        if (multi) return multi;
      }
    }
    if (op === "cmd" && /^review\.view-/.test(arg)) reviewView = arg.slice(12);
    // Accept / Reject act on the change Previous / Next just selected: at a boundary between two adjacent
    // changes the caret alone cannot say which one is meant.
    const rs = el._rvSel;
    if (op === "cmd" && rs && (arg === "review.accept" || arg === "review.reject") && el._nxSel && el._nxSel.text === rs.text) arg = `${arg}-id=${rs.id}`;
    // Fit needs the surface size; a document opened after the last resize event may not have it yet.
    if (sc && op.startsWith("zoom-fit") && el._d && el._v) {
      el._d.pushEvent({ kind: 6, time_ms: performance.now(), width: el._v.clientWidth, height: el._v.clientHeight, dpr: window.devicePixelRatio || 1 });
      await el._d.tick();
    }
    const r = await el.shellAction(op, arg || "");
    if (op === "cmd" && /^review\.(accept|reject)/.test(arg)) {
      el._rvSel = null;
      // The next change slides into the resolved one's place: Next must land on it, not skip it.
      if (Number.isInteger(el._rvAt)) el._rvAt -= 1;
      await refreshReviewCount();
    }
    if (frac != null) {
      await new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok)));
      sc.scrollTop = Math.max(0, frac * sc.scrollHeight - sc.clientHeight / 2);
    }
    // xlsx: keep a ribbon / status-bar zoom as that sheet's zoomScale (saved when editable).
    return o.format === "xlsx" && /^zoom-(in|out|set)$/.test(op) ? (await el.shellAction("zoom-save", ""), r) : r;
  };
  // Home > Format Painter (#589): brush mode for an editable file.
  const painter = edit && full ? createPainter({ el: o.el, root, act, sync: () => sync(), life: signal }) : null;
  // Insert > Shape / Text Box: arm click-or-drag placement on the slide (one placement at a time).
  let cancelPlace = null;
  const place = (kind, now, ends) => {
    cancelPlace && cancelPlace();
    cancelPlace = armPlacement(o.el, kind, () => (track && track.touch(), sync()), now, ends);
  };

  attachDialogFrame(root, signal);

  // ---- injected rules for the viewer's shadow root ----
  let shadowStyle = null;
  function skin() {
    const sr = o.el.shadowRoot;
    if (!sr || !full || shadowStyle?.isConnected || signal.aborted) return;
    shadowStyle = document.createElement("style");
    shadowStyle.textContent = SHADOW_CSS + DIALOG_CSS + (o.format === "docx" ? CANVAS_CSS : o.format === "pptx" ? DESK_CSS : "");
    sr.appendChild(shadowStyle);
  }

  const thumbs = o.format === "pptx" && full ? createThumbs() : null;
  let rail = null; // the rail's multi-selection (thumb-select.js), once the rail exists
  const fontBoxes =
    (o.format === "pptx" || o.format === "xlsx" || o.format === "docx") && edit && full
      ? attachFontBoxes({ root, act, ch: () => o.el._ch, refocus: () => docFocus.focus(), fail: (e) => o.el._emitError && o.el._emitError(e), sync: () => sync(), onApplied: (box, v) => fontList && fontList.note(box, v) })
      : null;
  // pptx Shape Format > Size: Height, Width and Rotation boxes (typed units, spinners, arrow keys); xlsx Page Layout > Scale; docx Layout > Paragraph.
  const sizeBoxes =
    edit && full
      ? attachSizeBoxes({ root, act, ch: () => o.el._ch, table: () => tableState(), refocus: () => docFocus.focus(), fail: (e) => o.el._emitError && o.el._emitError(e), sync: () => sync() })
      : null;
  // pptx: the Font box's list (Theme Fonts, Recently Used Fonts, All Fonts, each in its own face) and the Shapes gallery.
  const fontList =
    o.format === "pptx" && edit && full
      ? attachFontList({ root, el: o.el, ch: () => o.el._ch, boxes: () => fontBoxes, refocus: () => docFocus.focus(), fail: (e) => o.el._emitError && o.el._emitError(e) })
      : null;
  const shapes =
    o.format === "pptx" && edit && full
      ? attachShapeGallery({ root, el: o.el, refocus: () => docFocus.focus(), place: (kind, now, ends) => place(kind, now, ends), change: (kind) => act("cmd", "format.change-shape=" + kind).catch(fail), fail: (e) => o.el._emitError && o.el._emitError(e) })
      : null;
  // pptx Insert > Table: the rows x columns grid and the Insert Table dialog.
  const tablePick =
    o.format !== "xlsx" && edit && full
      ? attachTablePicker({ root, el: o.el, insert: o.format === "docx" ? (r, c) => act("cmd", `insert.table=${r}x${c}`) : undefined, touched: () => (track && track.touch(), sync()), fail: (e) => o.el._emitError && o.el._emitError(e) })
      : null;
  const pickers =
    edit && full
      ? attachColorPickers({ spec: { xlsx: XLSX_SPEC, docx: DOCX_SPEC }[o.format], root, act, ch: () => o.el._ch, byKey, testId, refocus: () => docFocus.focus(), fail: (e) => o.el._emitError && o.el._emitError(e), sync: () => sync() })
      : null;
  const layouts =
    o.format === "pptx" && edit && full
      ? attachLayoutGallery({ root, el: o.el, act, ch: () => o.el._ch, testId, svg, refocus: () => docFocus.focus(), fail: (e) => o.el._emitError && o.el._emitError(e), sync: () => sync() })
      : null;
  // xlsx Format as Table and Word's Table Styles: the style gallery (a grid of thumbnails drawn from the engine's style definitions).
  const tables =
    o.format !== "pptx" && edit && full
      ? attachTableGallery({ root, el: o.el, act, testId, svg, refocus: () => docFocus.focus(), fail: (e) => o.el._emitError && o.el._emitError(e), sync: () => sync() })
      : null;
  // xlsx Home > Conditional Formatting: a menu of submenus and preview galleries (cf-menu.js), a chunk fetched on the first press.
  let cfMenu = null;
  let cfLoad = null;
  const cfPress = (btn, it) => {
    cfLoad ||= import("./cf-menu.js").then(
      (m) =>
        (cfMenu = m.attachCfMenu({
          root,
          el: o.el,
          testId,
          svg,
          run: (id) => act("cmd", id),
          // An item follows its command's enabled state in the engine's chrome, like the other dropdowns' items.
          disabled: (id) => cmdReader(o.el._ch)(id).dis,
          // The dialog's OK sends the rule as a command; the engine refusing it reaches the host like any other command's.
          dialog: (start) =>
            openCfDialog(
              root,
              start,
              CF_PRESETS.filter((x) => !x.cf && !/^home\.cf-(clear|manage)/.test(x.c)).map((x) => [x.c, x.l]),
              (id) => act("cmd", id).catch(fail),
              { focus: () => docFocus.focus() },
            ),
          refocus: () => docFocus.focus(),
          fail: (e) => o.el._emitError && o.el._emitError(e),
          sync: () => sync(),
        })),
      (e) => ((cfLoad = null), Promise.reject(e)),
    );
    return cfLoad.then((c) => c.press(btn, it)).catch(fail);
  };
  // Undo / Redo lists: a menu of the engine's steps under the arrow, a chunk fetched on the first press.
  let uhList = null;
  let uhLoad = null;
  const uhPress = (btn, it) => {
    uhLoad ||= import("./undo-list.js").then(
      (m) =>
        (uhList = m.attachUndoList({
          root,
          el: o.el,
          run: (id) => act("cmd", id),
          refocus: () => docFocus.focus(),
          fail: (e) => o.el._emitError && o.el._emitError(e),
          sync: () => sync(),
        })),
      (e) => ((uhLoad = null), Promise.reject(e)),
    );
    return uhLoad.then((l) => l.press(btn, it)).catch(fail);
  };
  // How many steps Undo and Redo can take, read from the engine (`host-undo-history`): the chrome's command state does not
  // know the history, so a button and its arrow stay off until the engine has said there is a step. `null` is unknown
  // (a new document, or a read that failed): off. Asked on the first sync after the chrome is ready, and again after
  // every command and every position change the unsaved-changes tracker sees.
  let stacks = null;
  let stacksAsking = false;
  let stacksAgain = false;
  let stacksFailed = false;
  const askStacks = () => {
    const d = o.el._d;
    if (!stepLists || !d) return;
    if (stacksAsking) {
      stacksAgain = true;
      return;
    }
    stacksAsking = true;
    hostRead(o.el, "host-undo-history", "").then(
      (r) => {
        stacksAsking = false;
        stacksFailed = false;
        stacks = { undo: r.undo.length, redo: r.redo.length };
        if (stacksAgain) {
          stacksAgain = false;
          askStacks();
        }
        sync();
      },
      (e) => {
        stacksAsking = false;
        stacksAgain = false;
        // The document was closed or replaced under the question: the new one is asked on its own.
        if (signal.aborted || o.el._d !== d) return;
        // Off rather than a stale count. `stacksFailed` keeps the sync below from asking again in a loop.
        stacks = null;
        stacksFailed = true;
        o.el._emitError(e);
        sync();
      },
    );
  };
  // Alt+Down on Undo or Redo (the button or its arrow) opens that list, like Excel's split buttons.
  root.addEventListener("keydown", (e) => {
    if (!stepLists || !e.altKey || e.key !== "ArrowDown") return;
    const t = e.target.closest?.(".qat button[data-k]");
    const it = t && byKey.get(t.dataset.k);
    const kind = it && (it.uh || (it.c === "edit.undo" ? "undo" : it.c === "edit.redo" ? "redo" : ""));
    const arrow = kind && root.querySelector(`.qat [data-uh="${kind}"]`);
    if (!arrow || arrow.disabled) return;
    e.preventDefault();
    void uhPress(arrow, byKey.get(arrow.dataset.k));
  });
  // pptx Notes pane: its code is a lazy chunk, fetched on the first click of the status-bar button.
  let pz = null;
  let pzLoad = null;
  // pptx zoom: attached once the element has painted its desk (the shadow root is built after mount).
  const pzTry = () => {
    if (o.format !== "pptx" || !full || pzLoad || !o.el.shadowRoot?.querySelector(".dom")) return;
    pzLoad = import("../pptx-zoom.js")
      .then((m) => (pz = m.attachZoom({ el: o.el, root, relNow: () => parseInt(q(".z")?.textContent, 10) || 100, onChange: () => sync(), nav: (dir) => void act(dir > 0 ? "nav-next" : "nav-prev").catch((e) => o.el._emitError(e)) })))
      .catch((e) => (o.el._emitError ? o.el._emitError(e) : console.error("nitro-xml: zoom", e)));
  };
  let notes = null;
  let notesLoad = null;
  const notesBtn = o.format === "pptx" && full ? $("[data-nts]") : null;
  const loadNotes = () =>
    (notesLoad ||= import("../pptx-notes.js").then((m) => (notes = m.attachNotes({ root, el: o.el, stage, button: notesBtn, edit, onEdit: () => (track && track.touch(), sync()) }))));
  // Find (find-replace.js) searches the notes too: it shows a match through this, and redraws the pane after a Replace.
  if (notesBtn) {
    o.el._nxNotesPane = {
      reveal: async (start, end) => (await loadNotes()).reveal(start, end),
      refresh: async () => {
        if (notes && notes.open) await notes.refreshNow();
      },
      flush: async () => {
        if (notes) await notes.flush();
      },
    };
  }
  // The status bar's Notes button and View > Show > Notes toggle the same pane; the ribbon's pressed state follows the button.
  const toggleNotes = () =>
    loadNotes().then((n) => (n.toggle(), sync())).catch((e) => o.el._emitError ? o.el._emitError(e) : console.error("nitro-xml: notes", e));
  notesBtn && notesBtn.addEventListener("click", () => void toggleNotes());
  let io = null;
  let railFocus = false; // the rail held focus when sync() rebuilt it
  let view = "normal"; // pptx: "normal" (rail + slide) | "sorter" (grid of every slide)

  // ---- state mirrored from the Rust chrome ----
  // Command state comes from the engine's chrome through `cmdReader`: a state map the engine sends while this frame
  // owns the ribbon, so nothing here queries a hidden ribbon.
  const ch = () => o.el._ch;
  /** The active sheet's print setup, as the engine's chrome carries it on the active sheet tab (`data-pl`); empty before there is one. */
  const pageLayoutState = () => {
    // Word: the caret's section (`data-wsect` on the strip).
    if (o.format === "docx") return JSON.parse(ch()?.querySelector("[data-wsect]")?.dataset.wsect || "{}");
    const raw = ch()?.querySelector('.t button[aria-current="true"]')?.dataset.pl;
    return raw ? JSON.parse(raw) : {};
  };
  /** The selected chart as the engine describes it: type, titles, legend, labels, gridlines (Excel: its range too). */
  const chartState = async () => {
    if (o.format === "xlsx") return (await o.el.shellAction("ui")).ui?.chart || null;
    const raw = ch()?.querySelector("[data-pchart]")?.dataset.pchart;
    return raw ? JSON.parse(raw) : null;
  };
  /** Excel: the table under the active cell as the grid carries it (name, range, options, what its filter shows). */
  const tableState = () => {
    const raw = o.el.shadowRoot?.querySelector(".xg-root")?.dataset.table;
    return raw ? JSON.parse(raw) : null;
  };
  /** Excel: the sparkline group of the active cell. */
  const sparkState = () => {
    const raw = o.el.shadowRoot?.querySelector(".xg-root")?.dataset.spark;
    return raw ? JSON.parse(raw) : null;
  };
  /** Excel: the PivotTable under the active cell (`{name, v, blocked, ...}`), or null. */
  const pivotState = () => {
    const raw = o.el.shadowRoot?.querySelector(".xg-root")?.dataset.pivotState;
    return raw ? JSON.parse(raw) : null;
  };
  /** Excel: the settings of the selected slicer, or null. */
  const slicerState = () => {
    const raw = o.el.shadowRoot?.querySelector(".xg-root")?.dataset.slicerState;
    return raw ? JSON.parse(raw) : null;
  };
  // Excel's Fields pane stands beside the grid while the active cell is in a PivotTable, until it is closed.
  let pivotPane = null;
  let pivotPaneOn = true;
  let pivotLoad = null;
  const syncPivotPane = (state) => {
    const pane = $(".pv-pane");
    if (!pane) return;
    const show = !!state && pivotPaneOn;
    if (show && !pivotPane) {
      pivotLoad ||= import("../xlsx-pivot-pane.js").then((m) => {
        pivotPane = m.mountPivotPane({ pane, el: o.el, root });
        pane.querySelector(".cm-x").addEventListener("click", () => setPivotPane(false));
        syncPivotPane(pivotState());
      });
      pivotLoad.catch((e) => ((pivotLoad = null), o.el._emitError(e)));
      return;
    }
    if (pane.hidden === show) pane.hidden = !show;
    if (pivotPane) pivotPane.sync(show ? state : null);
  };
  const setPivotPane = (on) => {
    pivotPaneOn = on;
    sync();
    if (!on) (o.el._v || o.el).focus({ preventScroll: true });
  };
  if (o.format === "xlsx" && edit && full) onEl("nitro-pivot-fields", () => setPivotPane(!pivotPaneOn));
  const q = (s) => ch() && ch().querySelector(s);
  let page = { at: 0, n: 0 };
  // PowerPoint comments (#1432): set once the comments code below has run; sync() tells it the slide and the chrome.
  let pcmSync = null;
  // Excel's comments pane, told of every sync the same way.
  let xcmSync = null;
  /** The Selection Pane; the panes beside it share its look. */
  const SEL_PANE = ".sel-pane:not(.anim-pane,.fmt-pane)";
  // PowerPoint's Selection Pane (lazy/pptx-selection-pane.js), once opened.
  let selPane = null;
  // PowerPoint's Animation Pane (lazy/pptx-animation-pane.js), once opened.
  let animPane = null;
  // PowerPoint's Format Shape pane (lazy/pptx-format-pane.js), once opened.
  let formatPane = null;
  // Redlines are opt-in in the engine (parity renders stay as upstream); the Office frame turns them on per document.
  const showRedlines = () =>
    Promise.resolve(act("cmd", "review.view-" + reviewView)).catch((e) => {
      // A document swapped under the call is re-armed by its own signal; anything else is real.
      if (!/disposed/.test(String(e && e.message))) o.el._emitError && o.el._emitError(e);
    });
  // Revision count on the Review tab: asked of the engine, never derived from the DOM.
  let countBusy = false;
  const refreshReviewCount = async () => {
    if (o.format !== "docx" || countBusy || !o.el.document) return;
    countBusy = true;
    try {
      const tc = o.el._tc;
      const n = (await (await import("../docx-review.js")).listChanges(o.el)).length;
      if (n !== reviewCount || tc !== o.el._tc) {
        reviewCount = n;
        sync();
      }
    } catch (e) {
      if (!/disposed/.test(String(e && e.message))) o.el._emitError && o.el._emitError(e);
    } finally {
      countBusy = false;
    }
  };
  if (o.format === "docx") {
    for (const ev of ["nitro-load", "nitro-parse-complete", "nitro-change", "nitro-track-changes"]) onEl(ev, () => void refreshReviewCount());
    void refreshReviewCount();
  }
  // Contextual tabs (Table Layout) show while the caret is in their context, and fall back to Home when it leaves.
  // The tab button only exists while its context holds, so tab counts and arrow-key order see no hidden tab.
  const setContext = (ctx, on) => {
    const here = $$(`[role=tab][data-ctx="${ctx}"]`);
    if (on && !here.length) {
      for (const n of Object.keys(tabsSpec).filter((k) => CONTEXT_TABS[k] === ctx)) $("[role=tablist]").insertAdjacentHTML("beforeend", tabButton(n, false));
    }
    if (!on) {
      for (const t of here) {
        const was = t.getAttribute("aria-selected") === "true";
        t.remove();
        if (was) selectTab("Home");
      }
    }
  };
  if (o.format === "docx" && edit && full) {
    onEl("nitro-table-context", (e) => setContext("table", !!e.detail.inTable));
    onEl("nitro-picture-context", (e) => (setContext("picture", e.detail.picked), sync()));
    // Word goes to the Header & Footer tab as a header opens, and back to Home as it closes.
    onEl("nitro-story-context", (e) => {
      const was = $('[role=tab][data-ctx="story"]');
      setContext("story", !!e.detail.part);
      if (e.detail.part && !was) selectTab("Header & Footer");
      sync();
    });
  }
  if (o.format === "docx" && edit) {
    onEl("nitro-parse-complete", showRedlines);
    onEl("nitro-track-changes", () => sync());
  }
  function sync() {
    if (signal.aborted) return;
    // Read-only viewers are ready once a page has painted; editors unlock on `nitro-parse-complete`.
    if (o.format === "docx" && !edit && o.el._d && o.el._d !== reviewDoc && o.el.shadowRoot?.querySelector(".dve-print-line")) {
      reviewDoc = o.el._d;
      showRedlines();
    }
    skin();
    if (!full) return;
    // PowerPoint offers Table Layout while a table, or a cell of one, is selected (the engine's chrome says so).
    if (o.format === "pptx" && edit) {
      setContext("table", ch()?.querySelector("[data-ptable]")?.dataset.ptable === "1");
      // ... Shape Format while shapes, lines, charts or groups are (a table has Table Layout), Picture Format while pictures are.
      const about = ch()?.querySelector("[data-pformat]")?.dataset;
      setContext("shape", about?.pformat === "1");
      setContext("picture", about?.ppicture === "1");
      // ... and Chart Design while a chart is (#1434).
      setContext("chart", !!ch()?.querySelector("[data-pchart]")?.dataset.pchart);
    }
    // Excel's Chart Design follows the grid: the engine marks its root while a chart is selected.
    if (o.format === "xlsx" && edit) {
      setContext("chart", o.el.shadowRoot?.querySelector(".xg-root")?.dataset.chart === "1");
      // ... and Table Design the table under the active cell.
      setContext("table", !!tableState());
      // ... and Sparkline the sparkline in it.
      setContext("spark", !!sparkState());
      // ... and Slicer the slicer that is selected.
      setContext("slicer", !!slicerState());
      // ... and the PivotTable tabs and the Fields pane the report it is in.
      const pivot = pivotState();
      setContext("pivot", !!pivot);
      syncPivotPane(pivot);
    }
    const tb = ch() ? [...ch().querySelectorAll(".t button")] : [];
    const at = tb.findIndex((b) => b.getAttribute("aria-current") === "true");
    page = { at, n: tb.length };
    if (pcmSync) pcmSync(at);
    if (xcmSync) xcmSync();
    if (selPane) selPane.sync();
    if (animPane) animPane.sync();
    if (formatPane) formatPane.sync();
    // The Find & Replace dialog (find-replace.js) is find UI too: the Find toggle follows it.
    const findOpen = (!!q(".f") && !q(".f").hidden) || (!!q(".nx-fr") && !q(".nx-fr").hidden);
    pzTry();
    const zoomTxt = (pz && pz.text()) || (q(".z") || {}).textContent || "100%";
    const zoom = parseInt(zoomTxt, 10) || 100;
    const xg = o.el.shadowRoot?.querySelector(".xg-root");
    // In a table, Filter, Clear and Reapply act on the table's own filter.
    const xt = tableState();
    const spark = sparkState();
    const slicer = slicerState();
    const pivot = pivotState();
    const afOn = xt ? xt.filterButton : xg?.dataset.af === "1";
    const afFiltered = xt ? !!xt.found : xg?.dataset.afFiltered === "1";
    // "N of M records found" while a filter hides rows (Excel's status bar).
    const found = $("[data-af-found]");
    if (found) {
      const t = (xt && xt.found) || xg?.dataset.afFound || "";
      if (found.textContent !== t) found.textContent = t;
      found.hidden = !t;
    }
    // The active cell is inside a PivotTable: Excel's PivotTable context, as a status-bar hint.
    const pivotHint = $("[data-pivot-hint]");
    if (pivotHint) {
      const t = xg?.dataset.pivot ? `PivotTable: ${xg.dataset.pivot}${slicer || (pivot && !pivot.blocked) ? "" : " (read-only)"}` : "";
      if (pivotHint.textContent !== t) pivotHint.textContent = t;
      pivotHint.hidden = !t;
    }
    const rd = cmdReader(ch());
    readHostCommands();
    if (o.hosted) {
      for (const b of $$(".fm [data-f]")) b.hidden = named(hostHidden, FILE_ID[b.dataset.f]);
      $("[data-q=open]").hidden = named(hostHidden, "file.open");
    }
    for (const b of [...$$(".rbn .rb:not([data-hcmd])"), ...$$(".qat .ib")]) {
      const it = byKey.get(b.dataset.k);
      if (it.freeze) {
        // Excel swaps the menu's first entry for Unfreeze Panes while the sheet is frozen.
        const first = it.m[0];
        first.l = first.t = tb[at]?.dataset.vz === "1" ? "Unfreeze Panes" : "Freeze Panes";
        first.c = first.l === "Freeze Panes" ? "view.freeze-panes" : "view.unfreeze-panes";
      }
      let dis = !ch();
      let on = false;
      if (it.n) {
        b.hidden = tb.length < 2;
        dis = at < 0 || at + it.n < 0 || at + it.n >= tb.length;
      } else if (it.c) {
        // Mirror the Rust ribbon's own enabled state where it has a control for the command.
        // PowerPoint and Word hide a button the strip does not emit, so a dead command
        // cannot stay clickable after the editor drops it.
        const m = rd(it.c);
        // A button that picks a value (`insert.media=video`) is there and enabled as its command is; only its pressed
        // state is its own.
        const cmd = it.c.includes("=") ? rd(it.c.slice(0, it.c.indexOf("="))) : m;
        dis =
          dis ||
          !ready(ch()) ||
          cmd.dis ||
          named(hostOff, it.c) ||
          (it.c === "sheet.delete" && tb.length < 2) ||
          (it.c === "data.filter-clear" && !afFiltered) ||
          (it.c === "data.filter-reapply" && !afOn) ||
          (stepLists && (it.c === "edit.undo" || it.c === "edit.redo") && !(stacks && stacks[it.c === "edit.undo" ? "undo" : "redo"] > 0));
        // The first sync with the chrome in place asks the engine how deep the history is.
        if (stepLists && stacks === null && !stacksAsking && !stacksFailed && ready(ch())) askStacks();
        b.hidden = officeCommandHidden(o.format, ready(ch()), cmd.has) || named(hostHidden, it.c);
        on = it.c === "data.filter" ? afOn : m.on;
        if (it.kd) on = spark?.kind === it.kd;
        if (it.pvf) on = !!pivot && pivotPaneOn;
        // A button that stands for one value (Word's nine cell alignments) is down while the engine reports it.
        if (it.p && it.chk) on = ch()?.querySelector(`[data-${it.chk}]`)?.dataset[it.chk] === it.v;
        if (it.c === "home.format-painter") on = !!painter && painter.armed;
        // A toggle that mirrors a per-sheet view flag (Formulas > Show Formulas) reads it off the active tab.
        if (it.vw && it.p) on = at >= 0 && tb[at].dataset[it.vw] === "1";
      } else if (it.rc) {
        const text = reviewCount === 1 ? "1 change" : `${reviewCount} changes`;
        setFace(b, text);
        b.setAttribute("aria-label", `${text}. Show the Reviewing Pane`);
        dis = false;
      } else if (it.rp) on = !($(".rev-pane")?.hidden ?? true);
      else if (it.cp) on = !($(".cm-pane")?.hidden ?? true);
      else if (it.sel) on = !($(SEL_PANE)?.hidden ?? true);
      else if (it.fp) on = !($(".fmt-pane")?.hidden ?? true);
      else if (it.ap) on = !($(".anim-pane")?.hidden ?? true);
      else if (it.tc) on = !!o.el._tc;
      else if (it.rv) on = it.rv === reviewView;
      else if (it.x) on = findOpen;
      else if (it.s) {
        on = !$(".pane").dataset.off && view !== "sorter";
        dis = dis || view === "sorter";
      } else if (it.nt) {
        on = notesBtn?.getAttribute("aria-pressed") === "true";
        dis = dis || !notesBtn || notesBtn.disabled;
      } else if (it.gl) on = o.el.hasAttribute("data-gridlines");
      else if (it.nv) on = !($(".nav-pane")?.hidden ?? true);
      else if (it.v) on = it.v === view;
      else if (it.fit) on = !!pz && pz.isFit();
      b.disabled = dis;
      // The Number format box names the active cell's format category (Excel's box); it keeps its own name until the engine reports one.
      if (it.nf) {
        setFace(b, ch()?.querySelector(".nx-cs")?.dataset.nf || it.l);
      }
      // Excel's button turns into Unprotect Sheet while the sheet is protected.
      if (it.prot) {
        const shown = xg?.dataset.protect ? "Unprotect Sheet" : it.l;
        if (setFace(b, shown)) {
          b.setAttribute("aria-label", shown);
          b.title = shown === it.l ? it.t : "Unprotect Sheet: let people change every cell again";
        }
      }
      if (it.p) b.setAttribute("aria-pressed", String(on));
      if (it.cb && it.pg) b.setAttribute("aria-checked", String(pageLayoutState()[it.pg] === true));
      // A check that mirrors a flag the engine's chrome reports (PowerPoint's Table Style Options: `data-pthr` ...).
      else if (it.xt) b.setAttribute("aria-checked", String(!!xt && !!xt[it.xt]));
      else if (it.slc) b.setAttribute("aria-checked", String(slicer?.[it.slc[0]] === it.slc[1]));
      else if (it.st) b.setAttribute("aria-checked", String(!!spark?.[it.st]));
      else if (it.pv) b.setAttribute("aria-checked", String(!!pivot?.[it.pv]));
      else if (it.cb && it.pck) b.setAttribute("aria-checked", String(ch()?.querySelector(`[data-${it.pck}]`)?.dataset[it.pck] === "1"));
      else if (it.cb) b.setAttribute("aria-checked", String(it.on1 ? at >= 0 && tb[at].dataset[it.vw] === "1" : at < 0 || tb[at].dataset[it.vw] !== "0"));
    }
    // Word's Styles gallery follows the caret paragraph's style (#928); the Rust chrome carries it.
    if (full && o.format === "docx") markCurrentStyle(root, byKey, q("[data-pstyle]")?.dataset.pstyle ?? null);
    for (const r of $$(".rd")) {
      r.textContent = r.dataset.r === "zoom" ? zoomTxt : tb.length > 1 ? `${at + 1} of ${tb.length}` : "";
      r.hidden = !r.textContent;
    }
    fontBoxes && fontBoxes.sync();
    sizeBoxes && sizeBoxes.sync();
    pickers && pickers.sync();
    for (const g of $$(".rg")) g.hidden = !g.querySelector(".rb:not([hidden]), .rd:not([hidden])");
    if (notesBtn) {
      notesBtn.disabled = !tb.length;
      notes && notes.sync(at);
    }
    $("[data-pos]").textContent = tb.length ? `${app.unit} ${at + 1} of ${tb.length}` : "";
    $("[data-track]").textContent = o.el._tc ? "Track Changes: On" : "";
    $("[data-find]").textContent = findOpen ? (q(".fs") || {}).textContent || "" : "";
    if (!pz || !$(".sb input").matches(":active")) $(".sb input").value = zoom;
    $(".sb .zl").textContent = zoomTxt;
    if (pz) pz.paint();
    for (const b of $$("[data-sv]")) {
      if (b.dataset.sv === "show") b.disabled = !tb.length;
      else b.setAttribute("aria-pressed", String(b.dataset.sv === view));
    }
    const pane = $(".pl");
    // Until the strip lists its slides, the rail keeps the skeleton rows it mounted with so the stage never shifts.
    if (pane && (tb.length || !pane.querySelector(".sk"))) {
      const sig = tb.map((b) => b.dataset.g + b.textContent).join("|");
      if (pane.dataset.sig !== sig) {
        pane.dataset.sig = sig;
        // Rebuilding the rail would drop keyboard focus from the thumbnail that had it.
        railFocus = pane.contains(root.getRootNode().activeElement);
        // What each slide's thumbnail shows now, by slide: a new, deleted or moved slide leaves the others as they are.
        const shown = new Map([...pane.children].map((b) => [b.dataset.sk, b.querySelector(".th")?._thumb]).filter(([k, r]) => k && r));
        pane.innerHTML = tb
          .map((b, i) => `<button type="button" role="option" aria-selected="${i === at}" data-g="${b.dataset.g}" aria-label="${app.unit} ${i + 1}: ${esc(b.textContent)}"><span class="n" aria-hidden="true">${i + 1}</span><span class="th"><span class="ph">${esc(b.textContent)}</span></span><span class="tt">${esc(b.textContent)}</span></button>`)
          .join("");
        // A thumbnail that has already rendered mounts in the same frame, so a rebuilt rail never flashes its labels.
        // One the renderer has not drawn yet keeps its last picture until it has (`data-old`).
        [...pane.children].forEach((b, i) => {
          if (tb[i].dataset.sk) b.dataset.sk = tb[i].dataset.sk;
          if (!thumbs) return;
          const box = b.querySelector(".th");
          const ready = thumbs.peek(b.dataset.g);
          const last = !ready && shown.get(b.dataset.sk);
          thumbs.mount(box, ready || last, false);
          if (last) box.dataset.old = "1";
        });
        lazyThumbs();
      }
      // Slides hidden from the show are dimmed, as PowerPoint draws them (`data-phidden` on the chrome lists their indexes).
      const hid = (ch()?.querySelector("[data-phidden]")?.dataset.phidden || "").split(",");
      // Sections (#1433): the first slide of each section carries its header (`data-sec`, drawn above the thumbnail).
      const heads = new Map();
      try {
        for (const [name, first, count] of JSON.parse(ch()?.querySelector("[data-psections]")?.dataset.psections || "[]")) if (count) heads.set(first, name);
      } catch (e) {
        // The engine wrote the list; one that does not parse is a bug to report, and the rail draws without headers.
        o.el._emitError && o.el._emitError(e);
      }
      // Roving tabindex: the rail is one Tab stop (the current slide); the arrow keys move within it.
      [...pane.children].forEach((b, i) => {
        const hidden = hid.includes(String(i));
        b.toggleAttribute("data-hidden", hidden);
        b.dataset.lb ||= b.getAttribute("aria-label");
        const head = heads.get(i);
        if (head != null) b.dataset.sec = head;
        else delete b.dataset.sec;
        b.setAttribute("aria-label", `${head != null ? `Section ${head}, ` : ""}${b.dataset.lb}${hidden ? " (hidden)" : ""}`);
        if (i === at) b.setAttribute("aria-current", "true");
        else b.removeAttribute("aria-current");
        b.setAttribute("aria-selected", String(i === at));
        b.tabIndex = i === (at < 0 ? 0 : at) ? 0 : -1;
      });
      if (railFocus && pane.children[at < 0 ? 0 : at]) pane.children[at < 0 ? 0 : at].focus({ preventScroll: true });
      railFocus = false;
      rail && rail.paint();
      pane.closest(".pane").hidden = view === "sorter" ? tb.length < 1 : tb.length < 2 || !!pane.closest(".pane").dataset.off;
      $(".prs").hidden = pane.closest(".pane").hidden || view === "sorter";
      if (view === "sorter" && pane.children[at]) pane.children[at].scrollIntoView({ block: "nearest" });
      // The rail follows the current slide, however it changed (PageDown, New Slide, Find): only when it changes, so a rail the
      // user scrolled stays put, and by its own scroll position, so the host page never moves. Not laid out yet: the next sync.
      const scroller = pane.closest(".pane");
      if (view === "sorter") delete pane.dataset.at;
      else if (pane.children[at] && pane.dataset.at !== String(at) && scroller.clientHeight) {
        pane.dataset.at = String(at);
        const [box, thumb] = [scroller.getBoundingClientRect(), pane.children[at].getBoundingClientRect()];
        if (thumb.top < box.top) scroller.scrollTop += thumb.top - box.top;
        else if (thumb.bottom > box.bottom) scroller.scrollTop += thumb.bottom - box.bottom;
      }
    }
    const sheets = $(".sheets");
    if (sheets) {
      const left = sheets.scrollLeft;
      // Patch the tab buttons in place when the sheet list is unchanged: this runs on every sync, and replacing the
      // buttons between a click and its dblclick (a switch re-renders) loses the dblclick's target, so
      // double-click rename never opened (Firefox dispatches it to the strip, not the tab).
      const kids = [...sheets.children];
      if (kids.length === tb.length && kids.every((k, i) => k.dataset.g === tb[i].dataset.g)) {
        kids.forEach((k, i) => {
          if (k.textContent !== tb[i].textContent) k.textContent = tb[i].textContent;
          k.setAttribute("aria-selected", String(i === at));
          if (i === at) k.setAttribute("aria-current", "true");
          else k.removeAttribute("aria-current");
          if (tb[i].dataset.tc) k.style.setProperty("--tc", tb[i].dataset.tc);
          else k.style.removeProperty("--tc");
        });
      } else {
        sheets.innerHTML = tb.map((b, i) => `<button type="button" role="tab" data-g="${b.dataset.g}" aria-selected="${i === at}"${i === at ? ' aria-current="true"' : ""}>${esc(b.textContent)}</button>`).join("");
        // Tab colours come from the file (`sheetPr/tabColor`); set through CSSOM so a strict CSP holds.
        tb.forEach((b, i) => b.dataset.tc && sheets.children[i].style.setProperty("--tc", b.dataset.tc));
      }
      sheets.parentElement.hidden = !tb.length;
      sheets.scrollLeft = left;
      sheetOverflow(); // buttons narrow the strip: settle that before scrolling the active tab in
      // An unlaid-out strip (clientWidth 0, e.g. while the host is hidden) cannot scroll yet: retry on the next sync.
      if (sheets.dataset.at !== String(at) && sheets.clientWidth) {
        sheets.dataset.at = String(at);
        sheets.children[at]?.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
      sheetOverflow();
    }
  }
  /** Show the scroll buttons only while the tab strip overflows; disable the one at its end. */
  function sheetOverflow() {
    const sheets = $(".sheets");
    if (!sheets) return;
    const max = sheets.scrollWidth - sheets.clientWidth;
    const over = max > 1;
    for (const b of $$(".shbar .sn")) {
      b.hidden = !over;
      b.disabled = b.dataset.sc === "-1" ? sheets.scrollLeft <= 0 : sheets.scrollLeft >= max - 1;
    }
  }
  onEl("nx-find-dialog", sync);
  let watchedDom = null;
  let watchedXg = null;
  // The grid observer only follows the AutoFilter attributes on `.xg-root`; a frame's DOM swap re-binds it but does
  // not re-sync (that ran the whole ribbon sync on every key paint and delayed the paint that follows).
  const bindGrid = () => {
    const dom = o.el.shadowRoot?.querySelector(".dom");
    if (dom && watchedDom !== dom) {
      watchedDom = dom;
      moGrid.observe(dom, { childList: true });
    }
    const xg = dom?.querySelector(".xg-root");
    if (xg && watchedXg !== xg) {
      watchedXg = xg;
      moGrid.observe(xg, { attributes: true, attributeOldValue: true, attributeFilter: ["data-af", "data-af-filtered", "data-af-found", "data-pivot", "data-chart", "data-table", "data-protect", "data-spark", "data-pivot-state", "data-slicer-state"] });
      return true;
    }
    return false;
  };
  const moGrid = new MutationObserver((recs) => {
    const rebound = bindGrid();
    // A frame writes these attributes whether or not they changed: only a changed one is worth a sync.
    if (rebound || recs.some((r) => r.type === "attributes" && r.oldValue !== r.target.getAttribute(r.attributeName))) sync();
  });
  // The engine announces a chrome change (`nx-chrome`, after a full ribbon / shell / overlay patch; a formula-bar-only
  // patch changes none of what sync reads) and the document announces its loads and first paint: no poll, no chrome
  // observer. One microtask per burst, so a sync sees the grid frame that arrived with its chrome.
  let queued = false;
  const watch = () => {
    bindGrid();
    sync();
  };
  const kick = () => {
    if (queued) return;
    queued = true;
    queueMicrotask(() => {
      queued = false;
      watch();
    });
  };
  // While this frame owns the ribbon, the engine renders no ribbon of its own (only the command state read above).
  // A document opened later gets the flag from `_frameChrome` (element.js); one already open is told now.
  const frameChrome = (on) => {
    o.el._frameChrome = on;
    if (o.el._d && o.el.shellAction)
      o.el.shellAction("ui", on ? "f" : "b").catch((e) => {
        // A document swapped under the call is re-armed by its own open; anything else is real.
        if (!/disposed/.test(String(e && e.message))) o.el._emitError && o.el._emitError(e);
      });
  };
  if (full) frameChrome(true);
  const WATCH_EVENTS = ["nx-chrome", "nitro-load", "nitro-parse-complete", "nitro-first-paint"];
  for (const ev of WATCH_EVENTS) onEl(ev, kick);
  watch();

  if (o.format === "xlsx" && full) {
    import("../xlsx-status-sum.js").then(({ mountSelStats }) => mountSelStats(o.el, $("[data-sel-stats]"), ch, signal));
    if (edit) import("../xlsx-status-mode.js").then(({ mountStatusMode }) => mountStatusMode(o.el, $("[data-status-mode]"), ch, signal)).catch((err) => o.el._emitError(err));
  }

  if (o.format === "docx" && full) {
    const sp = $("[data-spell-status]");
    if (sp) {
      const name = (l) => {
        try {
          return new Intl.DisplayNames(["en"], { type: "language" }).of(l) || l;
        } catch (_) {
          return l;
        }
      };
      onEl("nitro-spell", (ev) => {
        const { count, lang } = ev.detail || {};
        sp.hidden = false;
        sp.textContent = `${name(lang || "en-US")} \u00b7 ${count ? `${count} spelling issue${count === 1 ? "" : "s"}` : "no spelling issues"}`;
        sp.dataset.count = String(count | 0);
      });
      sp.addEventListener("click", () => o.el._spellNext && o.el._spellNext());
    }
  }

  // ---- events ----
  // The load diagnostics panel is a developer aid, not an Office command: a host reaches it with a `#diagnostics` link in its links strip.
  root.addEventListener("click", (e) => {
    if (!e.target.closest?.('.lnks a[href="#diagnostics"]')) return;
    e.preventDefault();
    void act("diagnostics-toggle").catch((x) => o.el._emitError && o.el._emitError(x));
  });
  root.addEventListener("click", (e) => {
    const t = e.target.closest("button");
    if (!t || !root.contains(t) || t.disabled || t.hidden) return;
    if (t.classList.contains("rgc")) return group(t.parentElement, !t.parentElement.dataset.open);
    if (t.dataset.mode) return o.onMode(t.dataset.mode);
    // A button the host added (`el.ribbon.add`, `registerCommand`).
    if (t.dataset.hcmd) return void (group(null), act("cmd", t.dataset.hcmd).catch(fail), back(e));
    if (t.dataset.q === "open") return void (allow("file.open") && pick.click());
    if (t.dataset.q === "theme") {
      const dark = root.dataset.theme !== "dark";
      const next = dark ? "dark" : base === "dark" ? "office" : base;
      if (o.theme === undefined) return setTheme(next);
      document.documentElement.dataset.theme = dark ? "dark" : "light";
      return void applyTheme(root, next);
    }
    if (t.closest(".dm")) {
      const m = byKey.get(t.dataset.k);
      const opener = dm._for;
      // A submenu replaces this menu's entries in place.
      if (m && m.m) return void dropdown(true, opener, m);
      dropdown(false);
      if (m && m.pl) return void place(m.pl);
      // The keyboard goes back to the document, as in Office: Delete or an arrow key next acts on what was just inserted, not on
      // the button whose menu it came from. A dialog or colour menu opened below takes it from there.
      docFocus.focus();
      if (!(m && m.pick)) group(null); // a colour menu still hangs from its button, which may be in an open group
      // Borders > Line Color / Line Style: the colour menu opens under the Borders button.
      if (m && m.pick && pickers) return void pickers.press(opener, { sp: "arrow", pick: m.pick });
      if (m && m.dlg?.startsWith("word:")) return void wordDialog(m.dlg);
      if (m && m.dlg === "slidesize") return void import("./slide-size-dialog.js").then((d) => d.openSlideSizeDialog(root, (id) => act("cmd", id), docFocus, ch(), m.v), fail);
      if (m && (m.dlg === "themecolors" || m.dlg === "themefonts"))
        return void import("./theme-variant-dialog.js").then((d) => d.openThemeVariantDialog(root, (id) => act("cmd", id), docFocus, ch(), m.dlg === "themecolors" ? "colors" : "fonts"), fail);
      if (m && m.dlg === "bullets") return void import("./bullets-dialog.js").then((d) => d.openBulletsDialog(root, (id) => act("cmd", id), docFocus, m.v), fail);
      if (m && m.dlg === "paragraph") return void import("./paragraph-dialog.js").then((d) => d.openParagraphDialog(root, (id) => act("cmd", id), docFocus, ch()), fail);
      if (m && m.dlg) return void import("./spacing-dialog.js").then((d) => d.openSpacingDialog(root, (id) => act("cmd", id), docFocus, m.dlg, ch()), fail);
      if (m && m.sel) return void toggleSelectionPane();
      if (m && m.ap) return void toggleAnimationPane();
      if (m && m.o) return void act(m.o, m.a).catch(fail);
      return void (m && act("cmd", m.c).catch(refused(m)));
    }
    if (t.dataset.k) {
      const it = byKey.get(t.dataset.k);
      if (it.sp && pickers) return void (group(null), pickers.press(t, it, e));
      if (it.dlg?.startsWith("word:")) return void (group(null), wordDialog(it.dlg));
      if (it.dlg === "autocorrect") return void (group(null), import("../pptx-autocorrect.js").then((d) => d.openAutocorrectDialog(root, o.el, docFocus), fail));
      if (it.dlg === "headerfooter") return void (group(null), import("./header-footer-dialog.js").then((d) => d.openHeaderFooterDialog(root, (id) => act("cmd", id), docFocus, ch()), fail));
      if (it.dlg === "smartart") return void (group(null), import("./smartart-dialog.js").then((d) => d.openSmartArtDialog(root, (id) => act("cmd", id), docFocus, o.el), fail));
      if (it.dlg === "equation") return void (group(null), import("./equation-dialog.js").then((d) => d.openEquationDialog(root, (id) => act("cmd", id), docFocus, o.el), fail));
      if (it.dlg === "symbol") return void (group(null), import("./symbol-dialog.js").then((d) => d.openSymbolDialog(root, o.el, docFocus, fail), fail));
      if (it.dlg === "icons") return void (group(null), import("./icon-dialog.js").then((d) => d.openIconDialog(root, o.el, docFocus, fail), fail));
      if (it.dlg === "chartdata") return void (group(null), import("./chart-data-dialog.js").then((d) => d.openChartDataDialog(root, (id) => act("cmd", id), docFocus, o.el), fail));
      if (it.dlg === "charttitles" || it.dlg === "chartrange")
        return void (group(null), Promise.all([import("./chart-look-dialog.js"), chartState()]).then(([d, chart]) => d.openChartLookDialog(root, (id) => act("cmd", id), docFocus, it.dlg.slice(5), chart), fail));
      // Table Design > Resize Table is a range box over the table's own state.
      if (it.dlg === "tablesize") return void (group(null), import("./chart-look-dialog.js").then((d) => d.openChartLookDialog(root, (id) => act("cmd", id), docFocus, "size", tableState()), fail));
      if (it.dlg === "showsetup") return void (group(null), import("./show-setup-dialog.js").then((d) => d.openShowSetupDialog(root, (id) => act("cmd", id), docFocus, ch()), fail));
      if (it.dlg === "background") return void (group(null), import("./background-dialog.js").then((d) => d.openBackgroundDialog(root, (id) => act("cmd", id), docFocus, ch()), fail));
      if (it.dlg) return void (group(null), import("./spacing-dialog.js").then((d) => d.openSpacingDialog(root, (id) => act("cmd", id), docFocus, it.dlg, ch()), fail));
      if (it.lay && layouts) return void (group(null), layouts.press(t, it));
      if (it.cfm) return void (group(null), cfPress(t, it));
      if (it.uh) return void (group(null), uhPress(t, it));
      if (it.tbl && tables && (it.gallery || o.format === "xlsx")) return void (group(null), tables.press(t, it));
      if (it.shg && shapes) return void (group(null), shapes.press(t, !!it.chg));
      if (it.spl) return void (group(null), import("./table-split.js").then((m) => m.openSplitDialog({ root, el: o.el, act, returnTo: null, fail }), fail));
      if (it.tbl && tablePick) return void (group(null), tablePick.press(t, e.detail === 0));
      if (it.box === "font" && fontList) return void (group(null), fontList.press(t));
      if (it.m) return dropdown(dm.hidden || dm._for !== t, t, it.box === "font" ? fontMenu(it) : it);
      if (it.rs) return void stepReview(it.rs);
      if (it.rp || it.rc) return void toggleReviewPane();
      if (it.cp) return void toggleCommentsPane();
      if (it.sel) return void (group(null), toggleSelectionPane());
      if (it.ap) return void (group(null), toggleAnimationPane());
      if (it.fp) return void (group(null), toggleFormatPane());
      if (it.cs) return void stepComments(it.cs);
      if (it.cm) return void commentCommand(it.cm);
      if (it.tc) return void import("../docx-track.js").then((m) => (m.toggle(o.el), sync()), (x) => o.el._emitError(x));
      if (it.nv) return void navToggle();
      if (it.fr) return void (group(null), o.el._nxFrOpen && o.el._nxFrOpen(it.fr));
      if (it.s) return paneToggle();
      if (it.nt) return void toggleNotes();
      if (it.gl) return void (o.el.toggleAttribute("data-gridlines"), sync());
      if (it.ss) return void (group(null), o.el.startSlideShow(it.ss === "begin" ? { from: 0 } : it.ss === "presenter" ? { from: 0, presenter: true } : {}).catch((x) => o.el._emitError(x)));
      if (it.v && !it.c) return setView(it.v);
      if (it.pl) return void (group(null), place(it.pl));
      if (it.c === "home.format-painter" && painter) return void (group(null), painter.press(e.detail), back(e));
      if (it.c) return void (group(null), act("cmd", it.c).catch(refused(it)), back(e));
      return void (group(null), act(it.x && t.getAttribute("aria-pressed") === "true" ? it.x : it.o, it.a), back(e));
    }
    if (t.closest(".pane, .sheets")) {
      // Ctrl+click and Shift+click build a selection of slides; the main view still shows the one just clicked.
      if (rail && view !== "sorter" && t.closest(".pane")) rail.click(e, t);
      act("sheet", t.dataset.g);
      // Rail buttons take focus on click (pointerdown is cancelled to keep the editor focused), so arrows work next.
      if (view !== "sorter" && t.closest(".pane")) t.focus({ preventScroll: true });
      // A sheet picked with the mouse is ready to type in.
      // A sheet tab press leaves focus on <body> like any ribbon button: give it back so Ctrl+S, typing and arrows reach the sheet.
      else if (t.closest(".sheets")) back(e);
      return;
    }
    if (t.dataset.sc) {
      const st = $(".sheets");
      return void st.scrollBy({ left: Number(t.dataset.sc) * st.clientWidth * 0.8, behavior: "smooth" });
    }
    if (t.dataset.sv) return t.dataset.sv === "show" ? void o.el.startSlideShow({}).catch((x) => o.el._emitError(x)) : setView(t.dataset.sv);
    if (t.dataset.z) {
      return void act(t.dataset.z === "reset" ? "zoom-set" : t.dataset.z === "fit" ? "zoom-fit" : t.dataset.z, t.dataset.z === "reset" ? "100" : "");
    }
    if (t.dataset.t) {
      // On a collapsed ribbon a tab click opens the body as an overlay instead of pushing the document down.
      if (ribbonCollapsed) ribbonPeek = true;
      selectTab(t.dataset.t);
      return void back(e);
    }
    if (t.classList.contains("col")) return void (toggleRibbon(), back(e));
    if (t.classList.contains("file")) return menu(menuEl.hidden);
    if (t.dataset.f) {
      menu(false);
      docFocus.focus();
      if (t.dataset.f === "open") allow("file.open") && pick.click();
      else if (t.dataset.f === "new") allow("file.new") && import("../blank-xlsx.js").then((m) => accept(m.blankFile())).catch((x) => o.el._emitError(x));
      else if (t.dataset.f === "sample") o.onSample();
      else if (t.dataset.f === "save") act("cmd", "file.save").catch((x) => o.el._emitError(x));
      else if (t.dataset.f === "print" || t.dataset.f === "pdf") act("cmd", t.dataset.f === "pdf" ? "file.export-pdf" : "file.print").catch((x) => o.el._emitError(x));
      else o.onClose && o.onClose();
    }
  });
  // A command run with the mouse leaves the keyboard with the document, whichever control it was (a toggle, a pane button, a
  // view, a menu that opens late). `back` above does it for the commands it knows; this is the rule for all of them: focus that
  // the press left nowhere, on something now hidden, or on a button of the frame goes to the document. A dialog, pane or menu that took it keeps it.
  root.addEventListener("click", (e) => {
    const b = e.detail > 0 && e.target.closest?.("button");
    if (!b || !b.closest(".rib, .tb, .foot")) return;
    const at = focused(root);
    const left = !at || at === document.body || (at !== o.el && !at.getClientRects().length) || (at.localName === "button" && at.closest(".rib, .tb, .foot") && !at.closest("[role=menu], .rg[data-open]"));
    if (left) docFocus.focus();
  });
  /** What a press the engine refused does: the error event, and in Word a message box with the reason (it did nothing one could see). */
  const refused = (it) => (e) => {
    fail(e);
    if (o.format === "docx") import("./word-dialogs.js").then((d) => d.showRefusal(root, it.l, e, docFocus)).catch(fail);
  };
  // Word: the right-click menu of the page.
  if (o.format === "docx" && edit && full)
    void import("./word-menu.js").then((m) => {
      if (signal.aborted) return;
      m.attachWordMenu({
        el: o.el,
        act,
        open: (name) => {
          const send = (id) => act("cmd", id);
          if (name === "paragraph") return void import("./paragraph-dialog.js").then((d) => d.openParagraphDialog(root, send, docFocus, ch())).catch(fail);
          if (name === "split") return void import("./table-split.js").then((d) => d.openSplitDialog({ root, el: o.el, act, returnTo: null, fail })).catch(fail);
          if (name === "alt") return void import("./spacing-dialog.js").then((d) => d.openSpacingDialog(root, send, docFocus, "alt", ch())).catch(fail);
          wordDialog(name);
        },
        comment: () => void commentCommand("new"),
        fallback: () => docFocus.focus(),
        refused: (l) => refused({ l }),
        signal,
      });
    }).catch((e) => fail(e));
  /** One of Word's small dialogs (`word:<kind>`, word-dialogs.js). */
  const wordDialog = (dlg) => import("./word-dialogs.js").then((d) => d.openWordDialog(dlg.slice(5), root, (id) => act("cmd", id), docFocus, ch(), o.el)).catch(fail);
  const menuEl = $(".fm");
  function menu(open) {
    if (!menuEl) return;
    const f = $(".file");
    menuEl.hidden = !open;
    f.setAttribute("aria-expanded", String(open));
    if (open) {
      const r = f.getBoundingClientRect();
      const b = root.getBoundingClientRect();
      menuEl.style.left = r.left - b.left + "px";
      menuEl.style.top = r.bottom - b.top + "px";
      menuEl.querySelector("button").focus();
    }
  }
  document.addEventListener("pointerdown", (e) => menuEl && !menuEl.hidden && !e.composedPath().some((n) => n === menuEl || n === $(".file")) && menu(false), { signal });
  // Dropdown (number format): one popup, filled from the control's own entries.
  const dm = $(".dm");
  // The Font box's list: the element's names (`fontNames`, font-names.js) as the list opens, so a host can change them
  // while the document is open. Each entry is a key like any other control's, so a press runs `home.font-name=<name>`.
  function fontMenu(it) {
    const m = fontNamesFor(o.el).map((v, i) => {
      const y = { c: `home.font-name=${v}`, i: it.i, l: v, t: `${it.t}: ${v}`, tx: 1, k: `${it.k}:f:${i}` };
      byKey.set(y.k, y);
      return y;
    });
    return m.length ? { ...it, m } : it;
  }
  function dropdown(open, btn, it) {
    if (!dm) return;
    if (!open) {
      const b = dm._for;
      dm.hidden = true;
      dm._for = null;
      return void (b && b.setAttribute("aria-expanded", "false"));
    }
    pickers && pickers.close();
    layouts && layouts.close();
    tablePick && tablePick.close();
    shapes && shapes.close();
    tablePick && tablePick.close();
    fontList && fontList.close();
    cfMenu && cfMenu.close();
    const xg = o.el.shadowRoot?.querySelector(".xg-root");
    // In a table, Filter, Clear and Reapply act on the table's own filter.
    const xt = tableState();
    const afOn = xt ? xt.filterButton : xg?.dataset.af === "1";
    const afFiltered = xt ? !!xt.found : xg?.dataset.afFiltered === "1";
    // A mode item whose Rust control carries aria-pressed is a radio: the active mode shows a check.
    const rdm = cmdReader(ch());
    // Page Layout menus: an entry (`pg: [key, value]`) is checked when the active sheet's setup holds that value.
    const pl = it.m.some((m) => m.pg || m.pgNeed) ? pageLayoutState() : {};
    // The Slicer tab's menus tick what the selected slicer has (`slc: [key, value]`).
    const sl = it.m.some((m) => m.slc) ? slicerState() : null;
    const mode = (m) => {
      if (m.slc) return String(sl?.[m.slc[0]] === m.slc[1]);
      if (m.pg) return String(String(pl[m.pg[0]]) === String(m.pg[1]));
      // A value item (`chk`, Line Spacing) is checked when it is the value the engine reports for the selection (`data-p…` on the chrome).
      if (m.chk) {
        const s = ch() && ch().querySelector(`[data-${m.chk}]`);
        const have = s ? s.dataset[m.chk] : "";
        // A word value (Align Text's `middle`) matches as text, a number (Line Spacing's `1.0` against `1`) as a number.
        return String(have !== "" && (have === String(m.v) || Number(have) === Number(m.v)));
      }
      const c = m.c && rdm(m.c);
      return c && c.pr ? String(c.on) : null;
    };
    dm.classList.toggle("lvg", it.m.some((m) => m.lv));
    dm.innerHTML = it.m
      .filter((m) => !m.pgOnly || pl[m.pg[0]] === m.pgOnly)
      // (A menu whose checks are matched by position keeps every entry.)
      .filter((m) => m.chk || m.ct || !named(hostHidden, m.c))
      .map((m) => {
        // An item follows its command's enabled state in the engine's chrome (Align, Rotate, Flip need a selected shape).
        // A Page Layout entry is also off when its state key is unset (Clear Print Area without one) or it only reports (Custom margins).
        const dis = (m.c === "data.filter-clear" && !afFiltered) || (m.c === "data.filter-reapply" && !afOn) || !!(m.c && (rdm(m.c).dis || named(hostOff, m.c))) || !!m.pgOnly || !!(m.pgNeed && !pl[m.pgNeed]);
        const label = m.pgOnly && Array.isArray(pl.mv) ? `${m.l}: ${pl.mv.join(", ")} in` : m.prot && xg?.dataset.protect ? "Unprotect Sheet..." : m.l;
        const on = mode(m);
        const a = on ? ` role="menuitemradio" aria-checked="${on === "true"}"` : ' role="menuitem"';
        return `<button type="button"${a} tabindex="-1" data-testid="${esc(testId(m))}" data-k="${m.k}"${m.pl ? ' class="sg"' : m.tx ? ' class="tx"' : m.m ? ' class="hasm" aria-haspopup="menu"' : ""}${dis ? " disabled" : ""}>${m.ss ? `<i class="ssw" aria-hidden="true" style="background:${m.ss[0]};border-color:${m.ss[1]};color:${m.ss[2]}${m.ss[3] ? ";box-shadow:2px 2px 2px rgba(0,0,0,.4)" : ""}">Abc</i>` : m.wa ? `<i class="wsw" aria-hidden="true" style="color:${m.wa[0]}${m.wa[1] ? `;-webkit-text-stroke:1px ${m.wa[1]}` : ""}${m.wa[2] ? ";text-shadow:2px 2px 2px rgba(0,0,0,.45)" : ""}">A</i>` : m.lv ? `<i class="lvs" aria-hidden="true">${m.lv.map((n) => `<b>${esc(n)}</b>`).join("")}</i>` : m.sw ? `<i class="tsw" aria-hidden="true" style="--h:${m.sw[0]};--a:${m.sw[1]};--b:${m.sw[2]}"></i>` : m.cs ? `<i class="csw" aria-hidden="true">${m.cs.map((c) => `<b style="background:#${c}"></b>`).join("")}</i>` : m.i ? svg(m.i) : ""}<span>${esc(label)}</span></button>`;
      })
      .join("");
    dm.setAttribute("aria-label", it.l);
    // A value menu (Line Spacing) shows what the text selection's paragraphs hold: the engine reads that off the
    // selection, which only the caret layer knows, so it is asked as the menu opens and the checks follow its answer.
    const refresh = it.m.some((m) => m.chk) && o.el._nxPptxRefreshSelectionState;
    if (refresh) {
      refresh().then(
        () => {
          if (dm.hidden || dm._for !== btn) return;
          dm.querySelectorAll("button").forEach((b, i) => b.setAttribute("aria-checked", mode(it.m[i])));
        },
        (e) => o.el._emitError(e),
      );
    }
    // Chart Design's menus tick what the selected chart has (`ct: [key, value]`), and grey what it can't have: a pie has
    // no gridlines, and only a pie or doughnut has percentages.
    if (it.m.some((m) => m.ct))
      chartState().then((chart) => {
        if (dm.hidden || dm._for !== btn || !chart) return;
        dm.querySelectorAll("button").forEach((b, i) => {
          const m = it.m[i];
          b.setAttribute("role", "menuitemradio");
          b.setAttribute("aria-checked", String(chart[m.ct[0]] === m.ct[1]));
          b.disabled = m.need === "axes" ? !chart.axes : m.need === "round" ? chart.axes : false;
        });
      }, fail);
    const r = (btn.closest(".fb") || btn).getBoundingClientRect();
    const b = root.getBoundingClientRect();
    dm.style.left = r.left - b.left + "px";
    dm.style.top = r.bottom - b.top + "px";
    dm.hidden = false;
    dm._for = btn;
    btn.setAttribute("aria-expanded", "true");
    dm.querySelector("button").focus();
  }
  document.addEventListener("pointerdown", (e) => dm && !dm.hidden && !e.composedPath().some((n) => n === dm || n === dm._for) && dropdown(false), { signal });
  // Narrow frames (CSS container query) collapse each ribbon group to a chip; its buttons open as a popup.
  function group(g, open) {
    for (const x of $$(".rg[data-open]")) {
      if (x === g && open) continue;
      delete x.dataset.open;
      x.querySelector(".rgc").setAttribute("aria-expanded", "false");
      x.querySelector(".rr").style.cssText = "";
    }
    if (!g || !open) return;
    const r = g.querySelector(".rgc").getBoundingClientRect();
    const pop = g.querySelector(".rr");
    g.dataset.open = "1";
    g.querySelector(".rgc").setAttribute("aria-expanded", "true");
    // Where a fixed popup's top/left 0 lands depends on its containing block (the frame is a size container, and engines
    // differ on that), so measure the origin and place the popup in viewport terms from there: under its chip, on screen.
    pop.style.cssText = "top:0;left:0";
    const at = pop.getBoundingClientRect();
    const f = root.getBoundingClientRect();
    const left = Math.max(f.left + 4, Math.min(r.left, Math.min(f.right, innerWidth) - 4 - at.width));
    const top = r.bottom + at.height + 4 > innerHeight && r.top - at.height - 4 >= 0 ? r.top - at.height : r.bottom;
    pop.style.cssText = `top:${top - at.top}px;left:${left - at.left}px`;
    const first = [...pop.querySelectorAll(".rb")].find((b) => !b.disabled && !b.hidden);
    first && first.focus();
  }
  document.addEventListener("pointerdown", (e) => $(".rg[data-open]") && !e.composedPath().some((n) => n.classList?.contains("rg")) && group(null), { signal });
  function paneToggle() {
    const pane = $(".pane");
    if (!pane) return;
    if (pane.dataset.off) delete pane.dataset.off;
    else pane.dataset.off = "1";
    sync();
  }
  let navController = null;
  let reviewPane = null;
  async function toggleReviewPane() {
    const rp = $(".rev-pane");
    if (!rp) return;
    rp.hidden = !rp.hidden;
    if (!rp.hidden) {
      if (!reviewPane) {
        const { mountReviewPane } = await import("../docx-review.js");
        reviewPane = mountReviewPane({ pane: rp, el: o.el, edit, signal });
      }
      await reviewPane.refresh();
    }
    sync();
  }
  // ---- comments (lazy/docx-comments.js; PowerPoint and Excel: comments-pane.js over pptx-comments.js or xlsx-comments.js) ----
  let comments = null;
  const fail = (e) => o.el._emitError && o.el._emitError(e);
  // A closed dialog, menu or gallery hands the keyboard back to the document, as Office does: the next Delete, arrow key or
  // letter acts on the selection, not on the ribbon button that opened it. In the Slide Sorter the document is the grid of slides.
  const docFocus = { focus: () => (view === "sorter" ? $(".pane") : o.el._v || o.el).focus({ preventScroll: true }) };
  const pptxCm = o.format === "pptx";
  const xlsxCm = o.format === "xlsx";
  async function commentsModule() {
    if (pptxCm || xlsxCm) {
      const [m, p] = await Promise.all([pptxCm ? import("../pptx-comments.js") : import("../xlsx-comments.js"), import("../comments-pane.js")]);
      const cp = $(".cm-pane");
      if (!comments && cp) {
        comments = p.mountPane({
          pane: cp,
          marks: $(".cm-marks"),
          el: o.el,
          edit,
          root,
          src: m.paneSource(o.el, act),
          signal,
          slide: () => (pptxCm ? Math.max(0, page.at) : (o.el._d?._position?.sheet ?? Math.max(0, page.at))),
        });
        o.el[pptxCm ? "_pcmDraft" : "_xcmDraft"] = () => comments.draft();
      }
      return m;
    }
    const m = await import("../docx-comments.js");
    const cp = $(".cm-pane");
    if (!comments && cp) comments = m.mountCommentsPane({ pane: cp, el: o.el, edit, root, signal });
    return m;
  }
  // New Comment from the keyboard can arrive before the pane was ever opened; it mounts it first.
  if (o.format === "docx" && full) o.el._cmMount = () => commentsModule();
  // PowerPoint: Ctrl+Alt+M (and a bare `review.comment-new`) opens the draft through the element (pptx-comments.js).
  if (pptxCm && full && edit) o.el._pcmDraft = async () => (await commentsModule(), comments.draft());
  // Excel: Ctrl+Shift+F2 (and a bare `review.new-comment`) the same way (xlsx-comments.js). While its pane shows, it
  // follows the sheet, the active cell and every edit, undo included.
  if (xlsxCm && full && edit) o.el._xcmDraft = async () => (await commentsModule(), comments.draft());
  if (xlsxCm && full) {
    let due = 0;
    xcmSync = () => {
      if (due || !comments || $(".cm-pane").hidden) return;
      due = setTimeout(() => {
        due = 0;
        void comments.refresh().catch(fail);
      }, 120);
    };
  }
  async function toggleCommentsPane() {
    const cp = $(".cm-pane");
    if (!cp) return;
    try {
      await commentsModule();
      cp.hidden = !cp.hidden;
      if (!cp.hidden) await comments.refresh();
    } catch (e) {
      fail(e);
    }
    sync();
  }
  async function toggleSelectionPane() {
    const sp = $(SEL_PANE);
    if (!sp) return;
    try {
      if (!selPane) {
        const m = await import("../pptx-selection-pane.js");
        selPane = m.mountSelectionPane({ pane: sp, el: o.el, edit, root, send: act, signal });
      }
      sp.hidden = !sp.hidden;
      if (!sp.hidden) await selPane.refresh(true);
    } catch (e) {
      fail(e);
    }
    sync();
  }
  root.addEventListener("nitro-selection-pane", () => sync());
  async function toggleAnimationPane() {
    const ap = $(".anim-pane");
    if (!ap) return;
    try {
      if (!animPane) {
        const m = await import("../pptx-animation-pane.js");
        animPane = m.mountAnimationPane({ pane: ap, el: o.el, edit, root, send: act, signal });
      }
      ap.hidden = !ap.hidden;
      if (!ap.hidden) await animPane.refresh(true);
    } catch (e) {
      fail(e);
    }
    sync();
  }
  root.addEventListener("nitro-animation-pane", () => sync());
  /** `open` true only opens it (the right-click menu's Format Shape). */
  async function toggleFormatPane(open) {
    const fp = $(".fmt-pane");
    if (!fp) return;
    try {
      if (!formatPane) {
        const m = await import("../pptx-format-pane.js");
        const pickColor = (b, pick, make) => pickers && pickers.press(b, { sp: "arrow", pick, make, back: b });
        formatPane ||= m.mountFormatPane({ pane: fp, el: o.el, root, send: act, pickColor, leave: () => docFocus.focus(), signal });
      }
      const show = open === true || fp.hidden;
      if (show) await formatPane.refresh(true);
      formatPane.show(show);
      if (show) fp.querySelector("input:not(:disabled)")?.focus({ preventScroll: true });
    } catch (e) {
      fail(e);
    }
    sync();
  }
  root.addEventListener("nitro-format-pane", () => sync());
  if (o.format === "pptx" && edit && full) o.el._nxFormatPane = () => toggleFormatPane(true);
  async function stepComments(delta) {
    try {
      const m = await commentsModule();
      if (pptxCm || xlsxCm) return void (await comments.step(delta));
      await m.stepComment(o.el, delta);
    } catch (e) {
      fail(e);
    }
  }
  async function commentCommand(what) {
    try {
      const m = await commentsModule();
      if ((pptxCm || xlsxCm) && what === "new") return await comments.draft();
      // Delete is about the comment of the active cell, whether or not the pane was ever open.
      if (xlsxCm) await comments.refresh();
      if (what === "new") return await m.newComment(o.el);
      const id = comments.active;
      if (!id) throw Object.assign(new Error("select a comment first"), { name: "NitroError", code: "comment_not_found" });
      if (pptxCm) return void (await act("cmd", `review.comment-delete=${JSON.stringify({ id })}`), await comments.refresh(true));
      if (what === "delete") await o.el.deleteComment(id);
      else {
        const t = (await o.el.getComments()).comments.find((c) => c.id === id);
        await o.el.resolveComment(id, !(t && t.resolved));
      }
      await comments.refresh();
    } catch (e) {
      refused({ l: "Comments" })(e);
    }
  }
  root.addEventListener("nitro-comments-pane", () => sync());
  // A document with comments opens with highlights on and, when there is room, the pane showing.
  async function openComments() {
    if (!$(".cm-pane")) return;
    try {
      const m = await commentsModule();
      const n = await comments.refresh();
      if (!n) return;
      await m.showHighlights(o.el, true);
      if (root.clientWidth >= 900 && $(".cm-pane").hidden) {
        $(".cm-pane").hidden = false;
        await comments.refresh();
      }
      sync();
    } catch (e) {
      fail(e);
    }
  }
  // PowerPoint: the pane follows the slide and the engine's comment data. A deck that has comments mounts it (its
  // markers show on the slide) and, when there is room, opens it, once per load.
  let pcmTried = false;
  if (pptxCm && full) {
    pcmSync = (at) => {
      const d = ch()?.querySelector("[data-pcmslides]");
      const key = `${at}|${d ? d.dataset.pcmslides + d.dataset.pcomments : ""}`;
      if (comments) return comments.sync(key);
      if (!pcmTried && d && d.dataset.pcmslides) {
        pcmTried = true;
        void openPptxComments();
      }
    };
    onEl("nitro-load", () => {
      pcmTried = false;
      if (o.el._readonly) void openPptxComments();
    });
  }
  async function openPptxComments() {
    try {
      await commentsModule();
      const n = await comments.refresh(true);
      if (n && root.clientWidth >= 900 && $(".cm-pane").hidden) {
        $(".cm-pane").hidden = false;
        sync();
      }
    } catch (e) {
      fail(e);
    }
  }
  // The editor reports `nitro-parse-complete`; the read-only viewer has no edit session, only `nitro-load`.
  if (o.format === "docx" && full) for (const t of ["nitro-parse-complete", "nitro-load"]) onEl(t, () => void openComments());
  async function stepReview(delta) {
    try {
      const { stepChange } = await import("../docx-review.js");
      await stepChange(o.el, delta);
    } catch (e) {
      o.el._emitError && o.el._emitError(e);
    }
  }
  async function navToggle(openToTab) {
    const np = $(".nav-pane");
    if (!np) return;
    // Ctrl+F (openToTab) always shows the pane; only the View button toggles it closed.
    const opening = np.hidden || !!openToTab;
    np.hidden = !opening;
    if (opening) {
      if (!navController) {
        const { mountNavPane } = await import("../docx-nav.js");
        const actNav = async (op, arg) => {
          const r = await act(op, arg);
          return r && (typeof r === "string" ? JSON.parse(r) : r);
        };
        navController = mountNavPane({ pane: np, el: o.el, act: actNav, back: () => docFocus.focus() });
      }
      if (openToTab === "Results") navController.focusSearch();
      else if (openToTab) navController.switchTo(openToTab, true);
    }
    sync();
  }
  function selectTab(name, focus) {
    dropdown(false);
    pickers && pickers.close();
    layouts && layouts.close();
    tablePick && tablePick.close();
    shapes && shapes.close();
    tablePick && tablePick.close();
    fontList && fontList.close();
    cfMenu && cfMenu.close();
    for (const t of $$("[role=tab][data-t]")) {
      const on = t.dataset.t === name;
      t.setAttribute("aria-selected", String(on));
      t.tabIndex = on ? 0 : -1;
      if (on && focus) t.focus();
    }
    const p = $("#ox-p");
    p.setAttribute("aria-labelledby", "ox-t-" + name.replace(/\s+/g, "-"));
    $(".rbn-in").setAttribute("aria-labelledby", p.getAttribute("aria-labelledby"));
    $(".rbn-in").innerHTML = panel(name) + (edit || name !== "Home" ? "" : `<div class="rn" role="note">${svg("info")}<span><b>View only.</b> ${o.hosted ? `This ${app.noun} is open for reading.` : `${app.name} editing isn’t connected to the browser engine yet. <a href="./xlsx-full.html">Try the Excel demo</a> to edit.`}</span></div>`);
    if (o.hosted && name === "Home") mountHostButtons($(".rbn-in"), o.el, edit, svg("chevDown"));
    previewStyles($(".rbn-in"), byKey);
    renderRibbon();
    ribbonFit && ribbonFit.reveal($("[role=tab][data-t][aria-selected=true]"));
    rove();
    sync();
  }
  // Word's Styles gallery lists the document's quick styles from the engine (#928). The built-in
  // tiles stay until the engine answers with a list; a failed read is reported on the element.
  const styleGroup = o.format === "docx" && full ? tabsSpec.Home?.find((g) => g.g === "Styles") ?? null : null;
  const staticStyleRows = styleGroup ? styleGroup.rows : null;
  async function refreshStyleGallery() {
    const list = await readQuickStyles(o.el);
    styleGroup.rows = list && list.length ? quickStyleRows(list) : staticStyleRows;
    styleGroup.big = list && list.length ? [moreStyles(list)] : [];
    for (const x of [...styleGroup.rows.flat(), ...styleGroup.big.flatMap((b) => [b, ...b.m])]) byKey.set(x.k, x);
    if ($("[role=tab][data-t][aria-selected=true]")?.dataset.t === "Home") selectTab("Home");
  }
  if (styleGroup) onEl("nitro-parse-complete", () => void refreshStyleGallery().catch((e) => o.el._emitError(e)));
  // ---- ribbon collapse (lazy/ribbon/collapse.js) ----
  // `ribbonCollapsed` is the saved state. `ribbonPeek` is a tab click on a collapsed ribbon: the body shows
  // as an overlay under the tab row until Escape, an outside pointer press, or a ribbon command closes it.
  let ribbonCollapsed = full && getRibbonCollapsed();
  let ribbonPeek = false;
  // Measure-and-step-down fit of the groups to the frame width (lazy/ribbon/fit.js); an open group popup closes on a refit.
  const ribbonFit = full ? attachRibbonFit({ root, onRefit: () => group(null) }) : null;
  /** Shows the body unless it is collapsed (and not peeking); keeps the Collapse button and root in step. */
  function renderRibbon() {
    const p = $("#ox-p");
    if (!p) return;
    const peek = ribbonCollapsed && ribbonPeek;
    p.hidden = ribbonCollapsed && !ribbonPeek;
    root.toggleAttribute("data-peek", peek);
    // The overlay sits under the tab row; measured here and again on every frame resize.
    p.style.top = peek ? $(".tabs").offsetTop + $(".tabs").offsetHeight + "px" : "";
    // Focus must not stay inside a body that is now hidden: hand it to the active tab.
    if (p.hidden && p.contains(focused(root))) $("[role=tab][data-t][aria-selected=true]").focus({ preventScroll: true });
    const col = $(".col");
    const label = ribbonCollapsed ? "Expand the ribbon" : "Collapse the ribbon";
    col.setAttribute("aria-expanded", String(!p.hidden));
    col.setAttribute("aria-label", label);
    col.title = label;
    col.toggleAttribute("data-away", ribbonCollapsed);
    ribbonFit && ribbonFit.fit();
  }
  function toggleRibbon() {
    ribbonCollapsed = !ribbonCollapsed;
    ribbonPeek = false;
    setRibbonCollapsed(ribbonCollapsed);
    dropdown(false);
    renderRibbon();
  }
  function closePeek() {
    ribbonPeek = false;
    renderRibbon();
  }
  // Escape closes the overlay unless a menu, dropdown or gallery is open (those close first). Capture phase:
  // focus is often on the document, not on the ribbon, after a tab click.
  const onRibbonEscape = (e) => {
    if (!ribbonPeek || e.key !== "Escape" || (dm && !dm.hidden) || $(".rg[data-open]") || (menuEl && !menuEl.hidden)) return;
    e.preventDefault();
    closePeek();
    if (root.querySelector(".rib").contains(focused(root))) docFocus.focus();
  };
  const onRibbonPointer = (e) => ribbonPeek && !e.composedPath().includes($(".rib")) && closePeek();
  document.addEventListener("keydown", onRibbonEscape, true);
  document.addEventListener("pointerdown", onRibbonPointer);
  // A command run from the overlay (ribbon button or dropdown item) closes it. Menu openers do not.
  root.addEventListener("click", (e) => {
    const b = e.target.closest?.("button");
    if (ribbonPeek && b && b.closest(".rbn, .dm") && !b.dataset.t && !b.hasAttribute("aria-haspopup")) closePeek();
  });
  root.addEventListener("dblclick", (e) => {
    if (full && e.target.closest?.("[role=tab][data-t]")) toggleRibbon();
  });
  root.addEventListener("keydown", (e) => {
    // Ctrl+F1 (Office): show or hide the ribbon body. Acts only when the ribbon exists.
    if (e.key === "F1" && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && !e.repeat) {
      if (!full) return;
      e.preventDefault();
      return toggleRibbon();
    }
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    // A key pressed in the document comes from the viewer element, however deep in it.
    const t = root.contains(e.target) ? e.target : o.el;
    if (dm && !dm.hidden && (t.closest(".dm") || t === dm._for)) {
      const l = [...dm.querySelectorAll("button")];
      if (e.key === "Escape") {
        e.preventDefault();
        dropdown(false);
        group(null);
        return docFocus.focus();
      }
      if (e.key === "Tab") return dropdown(false);
      if (["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) {
        e.preventDefault();
        const i = l.indexOf(t);
        l[e.key === "Home" ? 0 : e.key === "End" ? l.length - 1 : (i + (e.key === "ArrowDown" ? 1 : -1) + l.length) % l.length].focus();
      }
      return;
    }
    if (e.key === "ArrowDown" && t.matches?.(".rb.dd")) {
      e.preventDefault();
      return t.click();
    }
    // Esc closes an open group or the File menu, and from any control of the frame it gives the keyboard back to the document.
    if (e.key === "Escape" && ($(".rg[data-open]") || (menuEl && !menuEl.hidden) || (!e.defaultPrevented && t.closest(".rib, .tb, .foot")))) {
      e.preventDefault();
      group(null);
      menu(false);
      return docFocus.focus();
    }
    const stepIn = (list, i, d) => {
      e.preventDefault();
      const n = list[(i + d + list.length) % list.length];
      n.focus();
      return n;
    };
    if (t.closest(".fm")) {
      const l = [...menuEl.querySelectorAll("button")];
      if (e.key === "ArrowDown" || e.key === "ArrowUp") stepIn(l, l.indexOf(t), e.key === "ArrowDown" ? 1 : -1);
      return;
    }
    if (t.matches("[role=tab][data-t]") && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
      const l = $$("[role=tab][data-t]").filter((x) => !x.hidden);
      e.preventDefault();
      selectTab(l[(l.indexOf(t) + (e.key === "ArrowRight" ? 1 : -1) + l.length) % l.length].dataset.t, true);
    } else if (t.closest(".sheets") && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
      const l = $$(".sheets button");
      stepIn(l, l.indexOf(t), e.key === "ArrowRight" ? 1 : -1);
    } else if (t.closest(".rbn") && ["ArrowRight", "ArrowLeft", "Home", "End"].includes(e.key) && !(t.localName === "input" && !(e.key === "ArrowLeft" ? t.selectionEnd === 0 : e.key === "ArrowRight" && t.selectionStart === t.value.length))) {
      const l = $$(".rbn .rb").filter((b) => !b.hidden && !b.disabled && b.offsetParent);
      const i = l.indexOf(t);
      if (i < 0) return;
      e.preventDefault();
      const n = l[e.key === "Home" ? 0 : e.key === "End" ? l.length - 1 : (i + (e.key === "ArrowRight" ? 1 : -1) + l.length) % l.length];
      cur = n;
      rove();
      n.focus();
    }
  });
  if (o.format === "docx" && full) {
    const ctrlFHandler = (e) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "f" && root.isConnected && (!o.hosted || e.composedPath().includes(root))) {
        e.preventDefault();
        e.stopPropagation();
        void navToggle("Results");
      }
    };
    document.addEventListener("keydown", ctrlFHandler, true);
    root._ctrlFCleanup = () => document.removeEventListener("keydown", ctrlFHandler, true);
  }
  let cur = null;
  function rove() {
    const l = $$(".rbn .rb").filter((b) => !b.hidden && !b.disabled && b.offsetParent);
    if (!l.includes(cur)) cur = l[0];
    for (const b of $$(".rbn .rb")) b.tabIndex = b === cur ? 0 : -1;
  }
  root.addEventListener("focusin", (e) => e.target.classList?.contains("rb") && ((cur = e.target), rove()));
  // A font box's input has to take focus from a press (it is typed into); every other control keeps focus where it was.
  root.addEventListener("pointerdown", (e) => root.contains(e.target) && e.target.closest(".rb, .szb, .dm button, .pane button, .sheets button, .sn, .sa, [role=tab][data-t]") && e.target.localName !== "input" && e.preventDefault());
  // A control showing or hiding changes the ribbon's width: measure again (a `disabled` flip does not).
  const rv = new MutationObserver((recs) => {
    rove();
    ribbonFit && recs.some((r) => r.type === "childList" || r.attributeName === "hidden") && ribbonFit.fit();
  });
  // The frame resize path: the document host grows into the freed space (flex body), and the element's own
  // observer re-fits it; here the overlay follows the tab row and the popups/rove state are refreshed.
  typeof ResizeObserver !== "undefined" && new ResizeObserver(() => (group(null), rove(), sheetOverflow(), ribbonPeek ? renderRibbon() : ribbonFit && ribbonFit.fit())).observe(root);
  full && document.fonts && document.fonts.ready.then(() => ribbonFit.fit());
  $(".sheets")?.addEventListener("scroll", sheetOverflow, { passive: true });
  if (edit && full && o.format === "xlsx") o.el._nxSheetTabs = attachSheetTabs({ root, o, act, settled: () => sheetPick, chrome: ch, onChange: () => (track && track.touch(), sync()), signal });
  full && rv.observe($(".rbn-in"), { subtree: true, attributes: true, childList: true, attributeFilter: ["disabled", "hidden"] });

  // A presentation's Find is the Find dialog (find-replace.js) however it is opened: the header search box hands what is
  // typed to it (the one query, the one match count) and goes on typing there; Ctrl+F and Ctrl+H reach it from anywhere
  // in the frame (this box, the notes pane, the rail), not only from the slide.
  // Word's Find is the Navigation pane (above); its Replace is the dialog, so only Ctrl+H opens that there.
  const dialogFind = () => o.format === "pptx" && !!o.el._nxFrOpen;
  if (o.format !== "xlsx" && full) {
    root.addEventListener(
      "keydown",
      (e) => {
        const k = (e.key || "").toLowerCase();
        if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || !(k === "h" || (k === "f" && dialogFind())) || !o.el._nxFrOpen) return;
        e.preventDefault();
        e.stopPropagation();
        o.el._nxFrOpen(k === "f" ? "find" : "replace");
      },
      true,
    );
  }
  // Save works from the search boxes too, as in Office: they keep their keys from the document, which matches the shortcuts.
  if (edit && full)
    root.addEventListener(
      "keydown",
      (e) => {
        if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || (e.key || "").toLowerCase() !== "s" || !e.target.closest(".srch, .nav-pane")) return;
        e.preventDefault();
        e.stopPropagation();
        act("cmd", "file.save").catch(fail);
      },
      true,
    );
  // Elsewhere the box drives the Rust find bar: the same find-open / find-query / find-next ops.
  const si = $(".srch input");
  if (si) {
    let opened = false;
    si.addEventListener("input", async () => {
      if (dialogFind()) {
        const query = si.value;
        si.value = "";
        return o.el._nxFrSearch(query);
      }
      if (!opened) {
        opened = true;
        await act("find-open");
      }
      act("find-query", si.value);
    });
    si.addEventListener("keydown", (e) => {
      if (dialogFind()) {
        if (e.key === "Enter") o.el._nxFrOpen("find");
      } else if (e.key === "Enter") act(e.shiftKey ? "find-prev" : "find-next");
      else if (e.key === "Escape") {
        si.value = "";
        opened = false;
        act("find-close");
        docFocus.focus();
      }
      e.stopPropagation();
    });
    si.addEventListener("keyup", (e) => e.stopPropagation());
  }
  let zt = 0;
  let pendingZoom = null;
  const zr = $(".sb input");
  // sync() copies the chrome readout back onto this range on a timer. Reading
  // `.value` when the debounce fires can undo a step that has not reached
  // zoom-set yet. Chromium headless also skips the native range step on arrow
  // keys, so the key handler applies the step and the queued percent is the
  // one that gets sent.
  const queueZoom = (value) => {
    pendingZoom = String(value);
    clearTimeout(zt);
    zt = setTimeout(() => {
      const v = pendingZoom;
      pendingZoom = null;
      if (v != null) pz ? pz.set(Number(v), true) : act("zoom-set", v);
    }, 60);
  };
  if (zr) {
    zr.addEventListener("input", () => queueZoom(zr.value));
    zr.addEventListener("change", () => {
      if (pendingZoom == null) queueZoom(zr.value);
    });
    zr.addEventListener("keydown", (e) => {
      const step = o.format === "pptx" ? 10 : Number(zr.step) || 10;
      const min = Number(zr.min) || 0;
      const max = Number(zr.max) || 100;
      let next = Number(pendingZoom != null ? pendingZoom : zr.value);
      if (e.key === "ArrowRight" || e.key === "ArrowUp") next += step;
      else if (e.key === "ArrowLeft" || e.key === "ArrowDown") next -= step;
      else if (e.key === "PageUp") next += step * 10;
      else if (e.key === "PageDown") next -= step * 10;
      else if (e.key === "Home") next = min;
      else if (e.key === "End") next = max;
      else return;
      e.preventDefault();
      next = Math.min(max, Math.max(min, next));
      zr.value = String(next);
      queueZoom(next);
    });
  }

  // ---- slide thumbnails (pptx pane): rendered from the real slides, only when scrolled into view ----
  function lazyThumbs() {
    if (!thumbs || typeof IntersectionObserver === "undefined") return;
    io && io.disconnect();
    const pl = $(".pl");
    io = new IntersectionObserver(
      (hits) => {
        for (const h of hits) {
          if (!h.isIntersecting) continue;
          const box = h.target.querySelector(".th");
          io.unobserve(h.target);
          if (!box || (box.dataset.live && !box.dataset.old)) continue;
          // A failed render leaves the slot as it was (the cache drops the job, so a later request retries); report it once.
          thumbs
            .render(h.target.dataset.g)
            .then((r) => box.isConnected && thumbs.mount(box, r))
            .catch((e) => o.el._emitError && o.el._emitError(e));
        }
      },
      { root: pl.closest(".pane"), rootMargin: "160px 0px" },
    );
    for (const b of pl.children) io.observe(b);
  }
  // Reorder: apply the edit, follow the moved slide, and re-seed the thumbnail renderer.
  let docName = "";
  async function moveSlide(from, to) {
    const d = o.el._d;
    if (!d || !edit) return;
    await d.applyEdit(JSON.stringify({ command: "insert.move-slide-to", from, to }));
    await o.el.shellAction("sheet", String(to));
    track && track.touch();
    thumbs.reorder(from, to, await d.save(), docName);
    const pl = $(".pl");
    if (pl) pl.dataset.sig = "";
    sync();
    // A drag leaves focus on <body> (the lifted thumbnail was rebuilt under the pointer): hand it to the moved slide,
    // so Ctrl+Z, Ctrl+Y and Ctrl+Up / Down work right after the drop.
    if (pl && pl.children[to] && !pl.contains(root.getRootNode().activeElement)) pl.children[to].focus({ preventScroll: true });
  }
  // The rail's multi-selection (thumb-select.js): ONE engine command for the whole set (one undo step), then show slide `show`,
  // refresh the thumbnails and select `picked` (null: just the shown slide).
  async function railEdit(command, slides, extra, show, picked) {
    const d = o.el._d;
    if (!d || !edit) return;
    await d.applyEdit(JSON.stringify({ command, slides, ...extra }));
    await o.el.shellAction("sheet", String(show));
    track && track.touch();
    await refreshThumbs();
    sync();
    if (picked) rail.set(picked);
    else rail.clear();
  }
  // Drag a set of slides so the first lands at index `to`; the thumbnails already rendered move with their slides.
  async function moveSlides(slides, to) {
    const d = o.el._d;
    if (!d || !edit) return;
    const count = slideCount();
    await d.applyEdit(JSON.stringify({ command: "insert.move-slides-to", slides, to }));
    await o.el.shellAction("sheet", String(to));
    track && track.touch();
    thumbs.reorderMany(slides, to, count, await d.save(), docName);
    const pl = $(".pl");
    if (pl) pl.dataset.sig = "";
    sync();
    rail.set(slides.map((_, i) => to + i));
    if (pl && pl.children[to] && !pl.contains(root.getRootNode().activeElement)) pl.children[to].focus({ preventScroll: true });
  }
  // Slides the viewer's chrome lists now (null while it lists none).
  const slideCount = () => (ch() ? ch().querySelectorAll(".t button").length : 0) || null;
  // The slides in the order the viewer lists them: each tab's slide part (`data-sk`), so a reorder that keeps the
  // count and the "Slide N" labels still reads as a change.
  const order = () => (ch() ? [...ch().querySelectorAll(".t button")].map((b) => b.dataset.sk ?? b.dataset.g).join("|") : "");
  // Reopen the thumbnail renderer on the current bytes (after a delete, duplicate, move, undo or redo).
  async function refreshThumbs() {
    const d = o.el._d;
    if (!thumbs || !d || !edit) return;
    thumbs.start(await d.save(), docName, slideCount());
    const pl = $(".pl");
    if (pl) pl.dataset.sig = "";
    sync();
  }
  // ---- Slide Sorter: the thumbnail list laid out as a grid over the whole canvas ----
  function setView(next) {
    if (!thumbs || next === view) return;
    view = next;
    const sorter = view === "sorter";
    root.dataset.view = view;
    stage.inert = sorter;
    $(".pl").dataset.grid = sorter ? "1" : "";
    if (sorter) {
      // Edits made in Normal view are not in the thumbnails the renderer cached.
      if (dirty) refreshThumbs().catch((e) => console.error("refreshThumbs", e && e.message || e));
      sync();
      $(".pane").tabIndex = -1;
      $(".pane").focus({ preventScroll: true });
    } else {
      sync();
      host().focus && host().focus({ preventScroll: true });
    }
  }
  // Rail width: drag the separator, or focus it and use Left/Right (Home/End for the limits).
  {
    const prs = $(".prs");
    const pane = $(".pane");
    if (prs && pane) {
      const set = (w) => {
        const v = Math.round(Math.max(120, Math.min(420, w)));
        pane.style.width = v + "px";
        prs.setAttribute("aria-valuenow", String(v));
        thumbs && $$(".pl .th[data-live]").forEach((b) => thumbs.fit(b));
      };
      prs.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        prs.setPointerCapture(e.pointerId);
        const x0 = e.clientX;
        const w0 = pane.getBoundingClientRect().width;
        const mv = (m) => set(w0 + m.clientX - x0);
        const up = () => {
          prs.removeEventListener("pointermove", mv);
          prs.removeEventListener("pointerup", up);
          prs.removeEventListener("pointercancel", up);
        };
        prs.addEventListener("pointermove", mv);
        prs.addEventListener("pointerup", up);
        prs.addEventListener("pointercancel", up);
      });
      prs.addEventListener("keydown", (e) => {
        const w = pane.getBoundingClientRect().width;
        const to = e.key === "ArrowRight" ? w + 16 : e.key === "ArrowLeft" ? w - 16 : e.key === "Home" ? 120 : e.key === "End" ? 420 : null;
        if (to === null) return;
        e.preventDefault();
        e.stopPropagation();
        set(to);
      });
    }
  }
  root.addEventListener("dblclick", (e) => {
    const b = view === "sorter" && e.target.closest && e.target.closest(".pane button[data-g]");
    if (!b) return;
    act("sheet", b.dataset.g);
    setView("normal");
  });
  root.addEventListener(
    "keydown",
    (e) => {
      if (view !== "sorter") {
        // Normal view, focus on a rail thumbnail: arrows step the active slide and the canvas follows.
        const rb = e.target.closest && e.target.closest(".pane button[data-g]");
        // Undo and redo work wherever focus is: right after a rail reorder it still sits on the thumbnail.
        if (rb && edit && !e.altKey && (e.ctrlKey || e.metaKey)) {
          const k = typeof e.key === "string" ? e.key.toLowerCase() : "";
          const cmd = k === "z" ? (e.shiftKey ? "edit.redo" : "edit.undo") : k === "y" && !e.shiftKey ? "edit.redo" : null;
          if (cmd) {
            e.preventDefault();
            e.stopPropagation();
            act("cmd", cmd).catch((err) => o.el._emitError(err));
            return;
          }
        }
        // Ctrl+Up / Ctrl+Down move the focused slide up or down, and Enter adds a new slide after it (as Ctrl+M does).
        // The commands act on the current slide, so the focused one is made current first.
        if (rb && edit && !e.altKey && !e.shiftKey && typeof e.key === "string") {
          const mod = e.ctrlKey || e.metaKey;
          const cmd = mod ? (e.key === "ArrowUp" ? "insert.move-slide-up" : e.key === "ArrowDown" ? "insert.move-slide-down" : null) : e.key === "Enter" ? "insert.slide" : null;
          if (cmd) {
            e.preventDefault();
            e.stopPropagation();
            (async () => {
              if (rb.getAttribute("aria-current") !== "true") await act("sheet", rb.dataset.g);
              await act("cmd", cmd);
            })().catch((err) => o.el._emitError(err));
            return;
          }
        }
        // The slide shortcuts the rail's context menu lists work with focus on the rail too: Ctrl+M, Ctrl+D, Delete, and the
        // slide clipboard (#1422) Ctrl+X, Ctrl+C, Ctrl+V.
        if (rb && edit && !e.altKey && !e.shiftKey && typeof e.key === "string") {
          const mod = e.ctrlKey || e.metaKey;
          const k = e.key.toLowerCase();
          const clip = { x: "home.cut-slide", c: "home.copy-slide", v: "home.paste-slides" };
          const cmd = mod ? (k === "m" ? "insert.slide" : k === "d" ? "insert.duplicate-slide" : clip[k] || null) : e.key === "Delete" || e.key === "Backspace" ? "home.delete-slide" : null;
          if (cmd && ((cmd !== "home.delete-slide" && cmd !== "home.cut-slide") || $(".pl").children.length > 1)) {
            e.preventDefault();
            e.stopPropagation();
            act("cmd", cmd).catch((err) => o.el._emitError(err));
            return;
          }
        }
        // Undo and redo work wherever focus is: right after a rail reorder it still sits on the thumbnail.
        if (rb && edit && !e.altKey && (e.ctrlKey || e.metaKey)) {
          const k = typeof e.key === "string" ? e.key.toLowerCase() : "";
          const cmd = k === "z" ? (e.shiftKey ? "edit.redo" : "edit.undo") : k === "y" && !e.shiftKey ? "edit.redo" : null;
          if (cmd) {
            e.preventDefault();
            e.stopPropagation();
            act("cmd", cmd).catch((x) => o.el._emitError(x));
            return;
          }
        }
        // Shift+Up / Shift+Down extend the selected slides from the anchor; the main view follows the moving end.
        if (rail && rb && edit && e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
          e.preventDefault();
          e.stopPropagation();
          const end = rail.extend(e.key === "ArrowDown" ? 1 : -1);
          const b = end === null ? null : $(".pl").children[end];
          if (b) {
            act("sheet", b.dataset.g).catch((err) => o.el._emitError(err));
            b.focus({ preventScroll: true });
            b.scrollIntoView({ block: "nearest" });
          }
          return;
        }
        if (rb && !e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
          const items = [...$(".pl").children];
          const at = items.indexOf(rb);
          const to = e.key === "ArrowDown" ? at + 1 : e.key === "ArrowUp" ? at - 1 : e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : null;
          if (to !== null) {
            e.preventDefault();
            e.stopPropagation();
            const b = items[Math.max(0, Math.min(items.length - 1, to))];
            rail && rail.collapse(items.indexOf(b));
            act("sheet", b.dataset.g);
            b.focus({ preventScroll: true });
            b.scrollIntoView({ block: "nearest" });
            return;
          }
        }
        // Normal view: PageUp/PageDown move slides even when focus sits outside the
        // viewer element — e.g. on a thumbnail button, whose keydown never reaches
        // the element's onkeydown shell handler (#527). xlsx keeps the keys for the
        // grid, and form controls / open menus keep their native meaning. Capture
        // + stopPropagation also keeps the element from navigating a second time
        // when focus is on the canvas itself.
        if (o.format === "pptx" || o.format === "docx") {
          if (!e.ctrlKey && !e.metaKey && !e.altKey && (e.key === "PageDown" || e.key === "PageUp")) {
            const t = e.target;
            if (!t.closest || !t.closest("input, textarea, select, .fm, .dm")) {
              e.preventDefault();
              e.stopPropagation();
              act(e.key === "PageDown" ? "nav-next" : "nav-prev");
            }
          }
        }
        // Normal view: Ctrl/Cmd+A, Ctrl/Cmd+G and Ctrl/Cmd+Shift+G reach the pptx
        // editor even when focus sits in the ribbon — e.g. on a ribbon button, whose
        // keydown never reaches the element's onkeydown shell handler (#713). The
        // chrome table carries these pptx-only (xlsx keeps Ctrl+G for Go To), and
        // form controls / open menus keep their native meaning. Capture +
        // stopPropagation also keeps the shell from running the command a second
        // time when focus is on the canvas itself.
        if (o.format === "pptx" && edit) {
          const t = e.target;
          const mod = e.ctrlKey || e.metaKey;
          const k = typeof e.key === "string" ? e.key.toLowerCase() : "";
          // While editing a shape's text, Ctrl+A selects that text (pptx-caret.js), not every object (#1138).
          const inText = k === "a" && !!(o.el._nxPptxEditing && o.el._nxPptxEditing());
          if (mod && !e.altKey && !inText && (k === "a" || k === "g") && (!t.closest || !t.closest("input, textarea, select, .fm, .dm"))) {
            const cmd = k === "g" ? (e.shiftKey ? "home.ungroup" : "home.group") : e.shiftKey ? null : "home.select-all";
            if (cmd) {
              e.preventDefault();
              e.stopPropagation();
              act("cmd", cmd).catch((x) => o.el._emitError(x));
            }
          }
        }
        return;
      }
      const t = e.target;
      if (t.closest && t.closest("input, textarea, select, .rbn, .tabs, .fm, .dm")) return;
      const items = [...$(".pl").children];
      const at = items.findIndex((b) => b.getAttribute("aria-current") === "true");
      const go = (i) => {
        const b = items[Math.max(0, Math.min(items.length - 1, i))];
        if (!b) return;
        act("sheet", b.dataset.g);
        b.focus({ preventScroll: true });
      };
      const cols = items.filter((b) => b.offsetTop === (items[0] || {}).offsetTop).length || 1;
      const mod = e.ctrlKey || e.metaKey;
      let handled = true;
      if (e.altKey) handled = false; // Alt+arrows reorder (thumb-drag.js)
      else if (e.key === "Escape" || e.key === "Enter") setView("normal");
      else if (!mod && e.key === "ArrowRight") go(at + 1);
      else if (!mod && e.key === "ArrowLeft") go(at - 1);
      else if (!mod && e.key === "ArrowDown") go(at + cols);
      else if (!mod && e.key === "ArrowUp") go(at - cols);
      else if (!mod && e.key === "PageDown") go(at + 1);
      else if (!mod && e.key === "PageUp") go(at - 1);
      else if (!mod && e.key === "Home") go(0);
      else if (!mod && e.key === "End") go(items.length - 1);
      else if (edit && !mod && (e.key === "Delete" || e.key === "Backspace")) items.length > 1 && act("cmd", "home.delete-slide").catch((x) => o.el._emitError(x));
      else if (edit && mod && e.key.toLowerCase() === "d") act("cmd", "insert.duplicate-slide").catch((x) => o.el._emitError(x));
      else if (edit && mod && e.key.toLowerCase() === "z") act("cmd", e.shiftKey ? "edit.redo" : "edit.undo").catch((x) => o.el._emitError(x));
      else if (edit && mod && e.key.toLowerCase() === "y") act("cmd", "edit.redo").catch((x) => o.el._emitError(x));
      else handled = false;
      if (handled) {
        e.preventDefault();
        e.stopPropagation();
      }
    },
    true,
  );
  // The slide on screen follows its edits into its rail thumbnail (thumb-live.js).
  const liveThumbs =
    thumbs && edit && $(".pl")
      ? attachLiveThumbs({
          el: o.el,
          thumbs,
          current: () => {
            const c = ch() && ch().querySelector('.t button[aria-current="true"]');
            return c ? c.dataset.g : null;
          },
          show: (g, r) => {
            const b = [...$(".pl").children].find((x) => x.dataset.g === g);
            if (b) thumbs.mount(b.querySelector(".th"), r);
          },
        })
      : null;
  liveThumbs && liveThumbs.watch();
  // F6 / Shift+F6 move focus to the next / previous region (the shortcut table lists them): ribbon tabs, slide rail, the slide, the
  // notes, the status bar. The slide's Tab cycles its shapes (pptx-caret.js), so this is how a keyboard user leaves the slide.
  full &&
    root.addEventListener("keydown", (e) => {
      if (e.key !== "F6" || e.ctrlKey || e.altKey || e.metaKey) return;
      const shown = (n) => !!n && !n.closest("[hidden]") && n.getClientRects().length > 0;
      const regions = [
        $(".tabs [role=tab][aria-selected=true]"),
        $(".pl [aria-current=true]"),
        host()._v || host(),
        $(".nts textarea"),
        $(".sb input"),
      ].filter((n) => n === (host()._v || host()) || shown(n));
      const path = e.composedPath();
      const at = regions.findIndex((n) => path.includes(n) || (n === (host()._v || host()) && path.includes(host()) && !fromFrame(e)));
      const to = regions[(Math.max(at, 0) + (e.shiftKey ? regions.length - 1 : 1)) % regions.length];
      e.preventDefault();
      e.stopPropagation();
      to.focus({ preventScroll: true });
    });
  rail = thumbs && edit && $(".pl") ? attachThumbSelect({ pl: $(".pl"), run: railEdit }) : null;
  // A press on a thumbnail of the selected set drags the whole set; a right-click outside the set selects just that slide.
  rail &&
    $(".pl").addEventListener(
      "contextmenu",
      (e) => {
        const b = e.target.closest && e.target.closest("button[data-g]");
        if (b && !rail.has(b)) rail.clear();
      },
      true,
    );
  thumbs &&
    $(".pl") &&
    attachThumbDrag($(".pl"), {
      enabled: () => edit && !!o.el._d,
      selected: (b) => (rail && rail.has(b) ? rail.indices() : []),
      move: (a, b, set) => (set.length > 1 ? moveSlides(set, b) : moveSlide(a, b)).catch((e) => o.el._emitError(e)),
    });
  thumbs &&
    edit &&
    $(".pl") &&
    attachThumbMenu({
      pl: $(".pl"),
      root,
      // Placed at the pointer, in viewport terms: beside the frame, not in it (see `isFixed` in frame-scope.js).
      menuRoot: o.hosted ? root.getRootNode() : root,
      act,
      ch,
      fallback: () => ($(".pl [aria-current=true]") || host()._v || host()).focus({ preventScroll: true }),
      onError: (e) => o.el._emitError(e),
    });
  const thumbSize = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => thumbs && $$(".pl .th[data-live]").forEach((b) => thumbs.fit(b)));
  thumbs && $(".pl") && thumbSize && thumbSize.observe($(".pl"));

  // ---- unsaved changes (editable workbooks) ----
  let state = "";
  let dirty = false;
  const setState = (text, kind) => {
    const i = $("[data-state]");
    if (!i) return;
    i.textContent = text || "";
    i.dataset.s = kind || "";
    i.title = kind === "ro" && !o.hosted ? "This format is view-only in the browser build: its editor is not wired to the WASM handle yet." : "";
  };
  const warn = (e) => dirty && (e.preventDefault(), (e.returnValue = ""));
  let track = null;
  if (edit) {
    track = trackDirty(o.el, (d) => {
      dirty = d;
      root.toggleAttribute("data-dirty", d);
      setState(d ? "Unsaved changes" : state === "saved" ? "Saved" : "No changes", d ? "dirty" : "clean");
    }, (edited) => edited && askStacks(), (e) => o.el._emitError(e));
    // A document opened into this element by any path (loadBuffer, a URL) starts clean: the frame's baseline is the new document's.
    // `rebase`: the element holds a new document, so this frame's baseline is that document's. `force`: the document needs
    // a save before it is clean (a repaired file), so the frame reads unsaved like the element does.
    o.el._dirtyFrame = async (rebase, force) => {
      if (rebase) {
        state = "";
        dirty = false;
        root.removeAttribute("data-dirty");
        setState("No changes", "clean");
        await track.rebase(true);
      }
      if (force) track.force();
    };
    onEl("nitro-save", (e) => {
      state = "saved";
      track.saved(e.detail);
    });
    // The host saves with `el.save()`, which fires no `nitro-save`: the element reads clean, and so does its own frame.
    if (o.hosted) onEl("nitro-change", (e) => dirty && !e.detail.dirty && void track.rebase());
    // The page around an element's own frame is the host's, and so is asking before it is left (`el.dirty`, `nitro-change`).
    if (!o.hosted) addEventListener("beforeunload", warn);
    // The engine's chrome and the typed-cell path both mutate behind the element: re-check after an action.
    const shell = o.el.shellAction.bind(o.el);
    o.el.shellAction = async (op, arg) => {
      if (signal.aborted) return shell(op, arg);
      const was = order();
      const r = await shell(op, arg);
      if (op === "cmd" || op.startsWith("formula-")) (track.touch(), askStacks());
      // New, delete, duplicate, move, undo and redo change the slide list the thumbnails were rendered from;
      // in Normal view only a changed slide order (which includes the count) matters, whatever command did it
      // (text edits are not re-rendered until the sorter opens).
      if (op === "cmd" && arg !== "file.save" && (view === "sorter" || /^edit\.(undo|redo)(-n:\d+)?$/.test(arg) || order() !== was)) await refreshThumbs();
      // Undo, redo and slide edits change the notes the pane shows.
      if (op === "cmd" && notes && notes.open) notes.refresh();
      return r;
    };
    onEl("nitro-edit", () => {
      track.touch();
      askStacks();
      sync();
    });
  }

  // ---- file picker + drag and drop ----
  const pick = document.createElement("input");
  pick.type = "file";
  pick.accept = app.ext;
  pick.hidden = true;
  pick.addEventListener("change", () => {
    const f = pick.files && pick.files[0];
    pick.value = "";
    f && accept(f);
  });
  root.append(pick);
  const okExt = (n) => app.ext.split(",").some((x) => n.toLowerCase().endsWith(x));
  function accept(f) {
    if (!okExt(f.name) && o.hosted) return o.el._emitError(Object.assign(new Error(`“${f.name}” is not a ${app.ext.split(",")[0]} file.`), { code: "unsupported_format" }));
    if (!okExt(f.name)) return ui.error(`“${f.name}” isn’t a ${app.ext.split(",")[0]} file. Choose a ${app.name} ${app.noun} to open.`);
    o.onFile(f);
  }
  let depth = 0;
  let wasHidden = true;
  const over = $(".over");
  // A file dragged over an element's own frame is the host page's to take, or the slide's (a picture).
  const hasFiles = (e) => !o.hosted && e.dataTransfer && [...e.dataTransfer.types].includes("Files");
  root.addEventListener("dragenter", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (!depth++) {
      wasHidden = over.hidden;
      drop("drag");
    }
    over.dataset.drag = "1";
  });
  root.addEventListener("dragover", (e) => hasFiles(e) && e.preventDefault());
  root.addEventListener("dragleave", (e) => {
    if (!hasFiles(e) || --depth > 0) return;
    depth = 0;
    delete over.dataset.drag;
    if (wasHidden) over.hidden = true;
    else drop("empty");
  });
  root.addEventListener("drop", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth = 0;
    delete over.dataset.drag;
    const f = e.dataTransfer.files[0];
    if (wasHidden) over.hidden = true;
    f && accept(f);
  });

  // ---- empty / loading / error states ----
  function drop(kind, text) {
    over.hidden = false;
    // No workbook on screen yet (opening, nothing open, or failed): keep Excel's "Ready" and the sheet tabs hidden
    // until ready(), so a placeholder Sheet1 tab and "Ready" never show while the file is still opening (#1331).
    // A drag over an open file leaves this alone.
    if (kind !== "drag") root.toggleAttribute("data-nofile", true);
    // Lines paint under this veil, before ready(). While it hit-tests, the first
    // click of a cold WebKit load lands on "Opening…" and the caret never appears.
    over.style.pointerEvents = kind === "loading" ? "none" : "";
    const ext = app.ext.split(",")[0];
    if (kind === "loading") {
      over.innerHTML = `<div class="drop" role="status"><div class="spin" aria-hidden="true"></div><h1>${esc(text || "Opening…")}</h1><p>Everything happens in your browser.</p></div>`;
      return;
    }
    over.innerHTML = `<div class="drop"><span class="tile" aria-hidden="true">${app.tile}</span>
<h1>${kind === "drag" ? `Drop to open` : `Drop a ${ext} here or click to browse`}</h1>
<p>The file is processed entirely in your browser. Nothing is uploaded.</p>
<p class="err" role="alert"${kind === "error" ? "" : " hidden"}>${esc(text || "")}</p>
<div class="row"><button type="button" class="btn pri" data-d="browse">Browse files</button>${o.onSample ? `<button type="button" class="btn" data-d="sample">Open the sample ${app.noun}</button>` : ""}</div></div>`;
    kind === "error" && over.querySelector(".err").scrollIntoView?.({ block: "nearest" });
  }
  over.addEventListener("click", (e) => {
    const b = e.target.closest("[data-d]");
    if (!b) return;
    b.dataset.d === "browse" ? pick.click() : o.onSample();
  });

  const ui = {
    root,
    el: o.el,
    doc(name, status) {
      $("[data-doc]").textContent = name || app.name;
      if (edit && name) {
        // A new document: what the last one could undo says nothing about it.
        stacks = null;
        stacksFailed = false;
        state = "";
        dirty = false;
        setState("No changes", "clean");
        track.rebase().then(() => o.el._nxRepairNeedsSave && track.force());
      } else setState(status, status === "Read-only" ? "ro" : "");
      notes && notes.refresh();
      // The style drawings follow the workbook's theme: a new document draws them again.
      tables && tables.reset();
      cfMenu && cfMenu.close();
    },
    /** Hand the opened file to the thumbnail renderer (pptx pane). */
    opened(bytes, name) {
      if (!thumbs) return;
      docName = name;
      liveThumbs && (liveThumbs.reset(), liveThumbs.watch());
      thumbs.start(bytes, name, slideCount());
      layouts && layouts.reset();
      const pl = $(".pl");
      if (pl) {
        pl.dataset.sig = "";
        sync();
      }
    },
    get dirty() {
      return dirty;
    },
    /** Serialise the current (possibly edited) workbook; used to carry edits across a mode switch. */
    async snapshot() {
      return edit && o.el._d ? o.el._d.save() : null;
    },
    /** Re-flag unsaved edits after a reopen (the reopened bytes are the edited ones, so a compare would read clean). */
    markDirty() {
      track && track.force();
    },
    loading: (t) => drop("loading", t),
    empty: () => drop("empty"),
    error: (m) => drop("error", m),
    ready: () => {
      over.hidden = true;
      root.removeAttribute("data-nofile");
    },
    /** The host's buttons or hidden commands changed: draw the open tab again. */
    hostButtons() {
      const open = $("[role=tab][data-t][aria-selected=true]")?.dataset.t;
      if (open === "Home") selectTab("Home");
      else sync();
    },
    destroy() {
      if (signal.aborted) return;
      life.abort();
      shadowStyle && shadowStyle.remove();
      if (full) frameChrome(false);
      track && track.destroy();
      io && io.disconnect();
      thumbSize && thumbSize.disconnect();
      liveThumbs && liveThumbs.destroy();
      thumbs && thumbs.stop();
      pivotPane && pivotPane.destroy();
      notes && notes.destroy();
      // What the element's own commands reach through this frame: its panes and its sheet tabs.
      for (const k of ["_nxNotesPane", "_cmMount", "_pcmDraft", "_xcmDraft", "_nxSheetTabs"]) delete o.el[k];
      pz && pz.destroy();
      fontBoxes && fontBoxes.destroy();
      sizeBoxes && sizeBoxes.destroy();
      fontList && fontList.destroy();
      shapes && shapes.destroy();
      tablePick && tablePick.destroy();
      pickers && pickers.destroy();
      layouts && layouts.destroy();
      tables && tables.destroy();
      cfMenu && cfMenu.destroy();
      uhList && uhList.destroy();
      removeEventListener("beforeunload", warn);
      o.el._dirtyFrame = null;
      document.removeEventListener("keydown", onRibbonEscape, true);
      document.removeEventListener("pointerdown", onRibbonPointer);
      root._ctrlFCleanup && root._ctrlFCleanup();
      navController && navController.destroy();
      moGrid.disconnect();
      rv.disconnect();
      o.el._nxWcDetach && o.el._nxWcDetach();
      root.remove();
      style.remove();
    },
  };
  if (full) selectTab("Home");
  // Alt KeyTips (keytips.js): Alt or F10 badges the tabs, letters pick a tab and run a control.
  const keyTips = full ? attachKeyTips({ root, refocus: docFocus.focus, page: !o.hosted }) : null;
  const destroyFrame = ui.destroy;
  ui.destroy = () => (keyTips && keyTips.destroy(), destroyFrame.call(ui));
  return ui;
}
