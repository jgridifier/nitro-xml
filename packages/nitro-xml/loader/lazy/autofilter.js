// SPDX-License-Identifier: MIT
/**
 * Excel AutoFilter menu, Alt+Down, refusal alerts and the Custom Sort entry (#577).
 * Lazy: loaded by `ha.js` on <nitro-xlsx> only, never part of the eager loader.
 *
 * Read-only viewers (view mode) may filter, as in Excel's read-only view: the criteria change the
 * rows on screen through the `view-filter` shell action, nothing becomes dirty and nothing is
 * saved. Sorting and switching the filter on or off need an editable document, because they
 * move cells or change the file's structure; those controls are disabled with the reason.
 */
import { applyChromePatch } from "./chrome-patch.js";

const STYLE = `
.xg-af-menu{position:fixed;z-index:40;width:272px;max-width:calc(100vw - 16px);max-height:calc(100vh - 16px);overflow:auto;padding:6px 0;
  background:var(--nx-bg,#fff);color:var(--nx-ink,#242424);
  border:1px solid var(--nx-border,#d1d1d1);border-radius:var(--nx-radius,4px);
  box-shadow:var(--nx-shadow,0 6px 20px rgba(0,0,0,.22));font:12.5px/1.3 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif);
  box-sizing:border-box}
.xg-af-menu[hidden]{display:none}
.xg-af-act{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:8px;width:100%;padding:6px 12px;cursor:pointer;color:inherit}
.xg-af-act:hover:not(:disabled){background:var(--nx-bg-subtle,#f3f2f1)}
.xg-af-act:focus-visible,.xg-af-btn:focus-visible,.xg-af-menu select:focus-visible,.xg-af-menu input:focus-visible{outline:2px solid var(--nx-accent,#107c41);outline-offset:-2px}
.xg-af-menu input[type=checkbox]:focus-visible{outline-offset:1px}
.xg-af-act:disabled{opacity:.55;cursor:default}
.xg-af-act svg{width:16px;height:16px;flex:none;fill:none;stroke:currentColor;stroke-width:1.6;stroke-linecap:round;stroke-linejoin:round}
.xg-af-act svg .a{stroke:var(--nx-accent,#107c41)}
.xg-af-sep{height:1px;margin:4px 0;background:var(--nx-border,#e1dfdd)}
.xg-af-srch{padding:4px 10px 6px}
.xg-af-search,.xg-af-cond input[type=text],.xg-af-cond select{box-sizing:border-box;width:100%;height:26px;padding:0 8px;border:1px solid var(--nx-border,#c8c6c4);
  border-radius:3px;background:var(--nx-bg,#fff);color:inherit;font:inherit}
.xg-af-cond{padding:4px 10px 6px;display:grid;gap:4px}
.xg-af-cond[hidden]{display:none}
.xg-af-cond fieldset{border:0;margin:0;padding:0;display:flex;gap:12px}
.xg-af-list{max-height:190px;overflow:auto;margin:0 10px 6px;padding:4px;border:1px solid var(--nx-border,#e1dfdd);border-radius:3px;background:var(--nx-bg,#fff)}
.xg-af-item{display:flex;align-items:center;gap:6px;padding:3px 4px;border-radius:2px;cursor:pointer}
.xg-af-item:hover{background:var(--nx-bg-subtle,#f3f2f1)}
.xg-af-item input{margin:0;accent-color:var(--nx-accent,#107c41);cursor:pointer;flex:none}
.xg-af-item span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1;min-width:0}
.xg-af-empty,.xg-af-note{padding:6px 12px;opacity:.75}
.xg-af-note{font-size:11.5px}
.xg-af-foot{display:flex;justify-content:flex-end;gap:6px;padding:6px 10px 2px;border-top:1px solid var(--nx-border,#e1dfdd)}
.xg-af-btn{box-sizing:border-box;min-width:64px;height:26px;padding:0 12px;border-radius:3px;
  border:1px solid var(--nx-border,#c8c6c4);background:var(--nx-bg-subtle,#f3f2f1);color:inherit;font:inherit;cursor:pointer}
.xg-af-btn:hover:not(:disabled){filter:brightness(.96)}
.xg-af-btn:disabled{opacity:.55;cursor:default}
.xg-af-ok{background:var(--nx-accent,#107c41);border-color:transparent;color:var(--nx-accent-contrast,#fff);font-weight:600}
.xg-af-vh{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0)}
.xg-af-busy{position:absolute;left:50%;top:8px;transform:translateX(-50%);z-index:45;padding:4px 12px;border-radius:12px;
  background:var(--nx-ink,#242424);color:var(--nx-bg,#fff);font:12px/1.4 var(--nx-font-sans,system-ui,sans-serif)}
.xg-af-alert{max-width:380px;border:1px solid var(--nx-border,#c8c6c4);border-radius:var(--nx-radius,4px);padding:16px 18px;
  background:var(--nx-bg,#fff);color:var(--nx-ink,#242424);font:13px/1.45 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif)}
.xg-af-alert::backdrop{background:rgba(0,0,0,.25)}
.xg-af-alert p{margin:0 0 14px}
`;

const SORT_ASC_SVG = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 17l3-10 3 10M6 14h4"/><path class="a" d="M17 5v14M14 16l3 3 3-3"/></svg>';
const SORT_DESC_SVG = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 7h6l-6 10h6"/><path class="a" d="M17 5v14M14 16l3 3 3-3"/></svg>';
const CLEAR_SVG = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 5h14l-5.5 6.5V18l-2.5 1.2v-7.7z"/><path class="a" d="M15.5 14.5l5 5M20.5 14.5l-5 5"/></svg>';

const READONLY_NOTE = "Read-only view: you can filter what you see, and the file is not changed. Sorting needs edit mode.";
const TABLE_READONLY_NOTE = "Read-only view: filtering and sorting a table need edit mode.";
const NUMBER_OPS = [
  ["equal", "Equals"],
  ["notEqual", "Does not equal"],
  ["greaterThan", "Is greater than"],
  ["greaterThanOrEqual", "Is greater than or equal to"],
  ["lessThan", "Is less than"],
  ["lessThanOrEqual", "Is less than or equal to"],
];
const TEXT_OPS = [
  ["equal", "Equals"],
  ["notEqual", "Does not equal"],
  ["begins", "Begins with"],
  ["notBegins", "Does not begin with"],
  ["ends", "Ends with"],
  ["notEnds", "Does not end with"],
  ["contains", "Contains"],
  ["notContains", "Does not contain"],
];
/** The most checklist rows put in the DOM at once; the rest is reached through Search. */
const LIST_CAP = 400;

const esc = (s) => String(s).replace(/[~*?]/g, "~$&");

/** UI operator + typed text -> a stored `customFilter` (wildcards carry begins / ends / contains). */
function toStored(op, text) {
  switch (op) {
    case "begins": return { operator: "equal", val: `${esc(text)}*` };
    case "notBegins": return { operator: "notEqual", val: `${esc(text)}*` };
    case "ends": return { operator: "equal", val: `*${esc(text)}` };
    case "notEnds": return { operator: "notEqual", val: `*${esc(text)}` };
    case "contains": return { operator: "equal", val: `*${esc(text)}*` };
    case "notContains": return { operator: "notEqual", val: `*${esc(text)}*` };
    default: return { operator: op, val: text };
  }
}

/** The reverse of `toStored`, to show a filter that came with the file. */
function fromStored({ operator, val }) {
  const m = /^(\*?)((?:[^*?~]|~.)*?)(\*?)$/.exec(val);
  const plain = (s) => s.replace(/~(.)/g, "$1");
  if (m && (operator === "equal" || operator === "notEqual") && (m[1] || m[3])) {
    const n = operator === "notEqual" ? "not" : "";
    if (m[1] && m[3]) return [`${n}${n ? "Contains" : "contains"}`, plain(m[2])];
    if (m[3]) return [n ? "notBegins" : "begins", plain(m[2])];
    return [n ? "notEnds" : "ends", plain(m[2])];
  }
  return [operator, val];
}

export function hostAction(el, op, arg = "") {
  const d = el.document;
  if (!d) return Promise.resolve({});
  if (!d._worker || typeof d._request !== "function") return Promise.resolve(d.shellAction(op, arg));
  d._events && d._events.flushNow && d._events.flushNow();
  // The worker may process the events just flushed (a pointer release that finished a fill) and paint them inside this
  // op; a mutation count that does not move lets the next tick short-circuit on the older painted grid (`wp.js`).
  // `shellAction` bumps it for the same reason; this path posts the op itself.
  d._nxMutGen = (d._nxMutGen | 0) + 1;
  return d
    ._request("sa", () => d._worker.postMessage({ type: "sa", op, arg: String(arg) }))
    .then((m) => JSON.parse(m.result || "{}"));
}

export function attach(el) {
  if (el._afAttached || el.localName !== "nitro-xlsx") return;
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!sr || !v) return;
  el._afAttached = 1;

  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);

  const uid = `xgaf${Math.random().toString(36).slice(2, 7)}`;
  const menu = document.createElement("div");
  menu.className = "xg-popup xg-af-menu";
  menu.setAttribute("part", "popup filter-menu");
  menu.setAttribute("role", "dialog");
  menu.setAttribute("data-testid", "autofilter-menu");
  menu.hidden = true;
  menu.innerHTML = `
    <button type="button" class="xg-af-act" data-af-act="sort-asc" data-testid="autofilter-sort-asc">${SORT_ASC_SVG}<span>Sort A to Z</span></button>
    <button type="button" class="xg-af-act" data-af-act="sort-desc" data-testid="autofilter-sort-desc">${SORT_DESC_SVG}<span>Sort Z to A</span></button>
    <div class="xg-af-sep" role="separator"></div>
    <button type="button" class="xg-af-act" data-af-act="clear-col" data-testid="autofilter-clear-col">${CLEAR_SVG}<span>Clear Filter</span></button>
    <button type="button" class="xg-af-act" data-af-act="cond-toggle" aria-expanded="false" aria-controls="${uid}c" data-testid="autofilter-cond-toggle"><span></span></button>
    <div class="xg-af-cond" id="${uid}c" role="group" aria-label="Filter by condition" hidden>
      <select aria-label="First condition" data-c="op1" data-testid="autofilter-op1"></select>
      <input type="text" aria-label="First value" data-c="val1" data-testid="autofilter-val1" />
      <fieldset><legend class="xg-af-vh">Combine conditions</legend>
        <label><input type="radio" name="${uid}r" value="and" checked /> And</label>
        <label><input type="radio" name="${uid}r" value="or" /> Or</label></fieldset>
      <select aria-label="Second condition" data-c="op2" data-testid="autofilter-op2"></select>
      <input type="text" aria-label="Second value" data-c="val2" data-testid="autofilter-val2" />
      <button type="button" class="xg-af-btn" data-af-act="cond-apply" data-testid="autofilter-cond-apply">Apply condition</button>
    </div>
    <div class="xg-af-sep" role="separator"></div>
    <div class="xg-af-srch"><input type="search" class="xg-af-search" placeholder="Search" aria-label="Search values" data-testid="autofilter-search" /></div>
    <div class="xg-af-list" role="group" aria-label="Filter values"></div>
    <div class="xg-af-note" data-af-note hidden></div>
    <div class="xg-af-foot">
      <button type="button" class="xg-af-btn xg-af-ok" data-testid="autofilter-ok">OK</button>
      <button type="button" class="xg-af-btn xg-af-cancel" data-testid="autofilter-cancel">Cancel</button>
    </div>
    <div class="xg-af-vh" role="status" aria-live="polite" data-af-live></div>`;
  sr.appendChild(menu);

  const q = (s) => menu.querySelector(s);
  const sortAscBtn = q('[data-af-act="sort-asc"]');
  const sortDescBtn = q('[data-af-act="sort-desc"]');
  const clearBtn = q('[data-af-act="clear-col"]');
  const condToggle = q('[data-af-act="cond-toggle"]');
  const condBox = q(".xg-af-cond");
  const condApply = q('[data-af-act="cond-apply"]');
  const op1 = q('[data-c="op1"]');
  const op2 = q('[data-c="op2"]');
  const val1 = q('[data-c="val1"]');
  const val2 = q('[data-c="val2"]');
  const searchEl = q(".xg-af-search");
  const listEl = q(".xg-af-list");
  const noteEl = q("[data-af-note]");
  const liveEl = q("[data-af-live]");
  const okBtn = q(".xg-af-ok");
  const cancelBtn = q(".xg-af-cancel");

  let state = null;
  let openBtn = null;
  let openKey = null; // the arrow's identity, to tell "same arrow" after a repaint replaced its node
  let query = "";
  let openSeq = 0;

  // A sheet filter's arrow is its column (`.xg-af[data-af-col]`); a table's button is the table and the column in it.
  const arrowKey = (b) => (b?.dataset?.tbId !== undefined ? `t${b.dataset.tbId}:${b.dataset.tbCol}` : b?.dataset?.afCol !== undefined ? `c${b.dataset.afCol}` : null);
  const arrowMenuArg = (key) => (key[0] === "t" ? `table:${key.slice(1)}` : key.slice(1));
  const arrowSelector = (key) => {
    if (key[0] !== "t") return `.xg-af[data-af-col="${key.slice(1)}"]`;
    const [id, col] = key.slice(1).split(":");
    return `.xg-tb[data-tb-id="${id}"][data-tb-col="${col}"]`;
  };
  const isReadonly = () => el._readonly !== false;
  const say = (t) => {
    liveEl.textContent = "";
    liveEl.textContent = t;
  };

  // ---- refusal alert (a native modal <dialog>: focus trap and Escape come with it) ----
  let alertDlg = null;
  function showAlert(message) {
    if (!alertDlg) {
      alertDlg = document.createElement("dialog");
      alertDlg.className = "xg-af-alert";
      alertDlg.setAttribute("role", "alertdialog");
      alertDlg.setAttribute("aria-label", "Cannot complete this command");
      alertDlg.setAttribute("data-testid", "autofilter-alert");
      alertDlg.innerHTML = '<p data-m></p><div class="xg-af-foot" style="border:0;padding:0"><button type="button" class="xg-af-btn xg-af-ok" autofocus data-testid="autofilter-alert-ok">OK</button></div>';
      alertDlg.addEventListener("click", (e) => {
        if (e.target.closest("button")) alertDlg.close();
      });
      alertDlg.addEventListener("close", () => focusGrid());
      sr.appendChild(alertDlg);
    }
    alertDlg.querySelector("[data-m]").textContent = message;
    if (!alertDlg.open) alertDlg.showModal();
    alertDlg.querySelector("button").focus();
  }

  // ---- busy state for work that may outlast a frame ----
  let busyEl = null;
  async function withBusy(label, work) {
    const timer = setTimeout(() => {
      busyEl = busyEl || document.createElement("div");
      busyEl.className = "xg-af-busy";
      busyEl.setAttribute("role", "status");
      busyEl.textContent = label;
      v.parentNode.appendChild(busyEl);
      el.setAttribute("aria-busy", "true");
    }, 120);
    try {
      return await work();
    } finally {
      clearTimeout(timer);
      busyEl?.remove();
      el.removeAttribute("aria-busy");
    }
  }

  function focusGrid() {
    const target = (!isReadonly() && el._nxpTa) || v;
    target && target.focus && target.focus({ preventScroll: true });
  }

  function closeMenu(refocus = false) {
    if (menu.hidden) return;
    menu.hidden = true;
    openBtn?.isConnected && openBtn.setAttribute("aria-expanded", "false");
    openBtn = null;
    openKey = null;
    state = null;
    query = "";
    openSeq++;
    if (refocus) focusGrid();
  }

  // ---- checklist ----
  function visibleItems() {
    if (!state) return [];
    const t = query.trim().toLowerCase();
    return state.values.filter((it) => !t || it.val.toLowerCase().includes(t));
  }
  const blanksShown = () => {
    if (!state || !state.hasBlanks) return false;
    const t = query.trim().toLowerCase();
    return !t || "(blanks)".includes(t);
  };

  function syncSelectAll() {
    const all = listEl.querySelector('[data-testid="autofilter-select-all"]');
    if (!all) return;
    const vis = visibleItems();
    const b = blanksShown();
    const total = vis.length + (b ? 1 : 0);
    const on = vis.filter((it) => it.checked).length + (b && state.blankChecked ? 1 : 0);
    all.checked = total > 0 && on === total;
    all.indeterminate = on > 0 && on < total;
    all.disabled = total === 0;
  }

  function makeItem(text, checked, attrs, cls = "xg-af-item") {
    const lbl = document.createElement("label");
    lbl.className = cls;
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = checked;
    for (const [k, val] of Object.entries(attrs)) cb.setAttribute(k, val);
    const span = document.createElement("span");
    span.textContent = text;
    lbl.append(cb, span);
    return lbl;
  }

  function renderList() {
    if (!state) return;
    const vis = visibleItems();
    const b = blanksShown();
    const frag = document.createDocumentFragment();
    frag.appendChild(makeItem("(Select All)", false, { "data-testid": "autofilter-select-all" }, "xg-af-item xg-af-all"));
    for (const it of vis.slice(0, LIST_CAP)) {
      frag.appendChild(makeItem(it.val, it.checked, { "data-af-idx": String(it.idx), "data-testid": "autofilter-value" }));
    }
    if (b) frag.appendChild(makeItem("(Blanks)", state.blankChecked, { "data-testid": "autofilter-blanks" }, "xg-af-item xg-af-blanks"));
    if (vis.length > LIST_CAP) {
      const more = document.createElement("div");
      more.className = "xg-af-empty";
      more.textContent = `${vis.length - LIST_CAP} more values: type in Search to narrow the list.`;
      frag.appendChild(more);
    }
    if (!vis.length && !b) {
      const empty = document.createElement("div");
      empty.className = "xg-af-empty";
      empty.textContent = "No matching values";
      frag.appendChild(empty);
    }
    listEl.replaceChildren(frag);
    syncSelectAll();
  }

  function fillOps(select, ops, withNone) {
    select.replaceChildren();
    if (withNone) select.add(new Option("(none)", ""));
    for (const [k, l] of ops) select.add(new Option(l, k));
  }

  function showCondition(data) {
    const numeric = !!data.numeric;
    // Excel words the sorts by what the column holds.
    const [up, down] = data.dates ? ["Sort Oldest to Newest", "Sort Newest to Oldest"] : numeric ? ["Sort Smallest to Largest", "Sort Largest to Smallest"] : ["Sort A to Z", "Sort Z to A"];
    menu.querySelector('[data-af-act="sort-asc"] span').textContent = up;
    menu.querySelector('[data-af-act="sort-desc"] span').textContent = down;
    const ops = numeric ? NUMBER_OPS : TEXT_OPS;
    condToggle.querySelector("span").textContent = numeric ? "Number Filters…" : "Text Filters…";
    fillOps(op1, ops, false);
    fillOps(op2, ops, true);
    val1.value = val2.value = "";
    q('input[value="and"]').checked = true;
    if (data.custom?.items?.length) {
      const [a, b] = data.custom.items.map(fromStored);
      if (![...op1.options].some((o) => o.value === a[0])) fillOps(op1, [...ops, [a[0], a[0]]], false);
      op1.value = a[0];
      val1.value = a[1];
      if (b) {
        if (![...op2.options].some((o) => o.value === b[0])) op2.add(new Option(b[0], b[0]));
        op2.value = b[0];
        val2.value = b[1];
      }
      q(`input[value="${data.custom.and ? "and" : "or"}"]`).checked = true;
    }
    const open = !!data.custom;
    condBox.hidden = !open;
    condToggle.setAttribute("aria-expanded", String(open));
  }

  function placeMenu(anchor) {
    menu.style.left = "0px";
    menu.style.top = "0px";
    menu.style.visibility = "hidden";
    menu.hidden = false;
    const origin = menu.getBoundingClientRect();
    const br = anchor.getBoundingClientRect();
    const mw = origin.width || 272;
    const mh = origin.height || 360;
    const vw = window.innerWidth || 1280;
    const vh = window.innerHeight || 800;
    const left = Math.max(4, Math.min(br.left, vw - mw - 4));
    let top = br.bottom + 2;
    if (top + mh > vh - 4 && br.top - mh - 2 >= 4) top = br.top - mh - 2;
    else top = Math.max(4, Math.min(top, vh - mh - 4));
    menu.style.left = left - origin.left + "px";
    menu.style.top = top - origin.top + "px";
    menu.style.visibility = "";
  }

  /** Open the menu for the host's `menuArg` (a column id, `table:<id>:<colId>`, or "" for the active cell's column), anchored at `anchor`. */
  async function openMenu(menuArg, anchor) {
    closeMenu(false);
    const seq = ++openSeq;
    openKey = arrowKey(anchor);
    openBtn = openKey ? anchor : null;
    openBtn?.setAttribute("aria-expanded", "true");
    const data = await hostAction(el, "host-autofilter-menu", String(menuArg));
    if (!el.isConnected || seq !== openSeq || !data || !Array.isArray(data.values)) {
      if (seq === openSeq) closeMenu(false);
      return false;
    }
    // The press that opened the menu repaints the grid, which replaces the arrow: anchor to the live one.
    if (openKey !== null && !anchor.isConnected) {
      anchor = sr.querySelector(arrowSelector(openKey)) || v;
      openBtn = anchor === v ? null : anchor;
      openBtn?.setAttribute("aria-expanded", "true");
    }
    state = {
      sheet: data.sheet | 0,
      // The table this menu filters (its own `<autoFilter>`), or null for the sheet's filter.
      table: data.table === undefined ? null : data.table | 0,
      colId: data.colId | 0,
      col: data.col | 0,
      headerRow: data.headerRow | 0,
      headerText: data.headerText || "",
      colLabel: data.colLabel || "",
      hasBlanks: !!data.hasBlanks,
      blankChecked: data.blankChecked !== false,
      isFiltered: !!data.isFiltered,
      opaque: !!data.opaque,
      truncated: !!data.truncated,
      values: data.values.map((x, idx) => ({ idx, val: String(x.val), checked: x.checked !== false })),
    };
    query = "";
    searchEl.value = "";
    const ro = isReadonly();
    sortAscBtn.disabled = ro;
    sortDescBtn.disabled = ro;
    const why = ro ? "Sorting needs edit mode" : "";
    sortAscBtn.title = sortDescBtn.title = why;
    // A table's filter is part of the file's table part: a read-only view cannot show it filtered (only sheet filters can).
    const tableRo = ro && state.table !== null;
    clearBtn.disabled = !state.isFiltered || tableRo;
    const title = state.headerText || `Column ${state.colLabel}`;
    menu.setAttribute("aria-label", `Filter ${title}`);
    clearBtn.querySelector("span").textContent = state.headerText ? `Clear Filter From "${state.headerText.trim()}"` : "Clear Filter";
    showCondition(data);
    const notes = [];
    if (tableRo) notes.push(TABLE_READONLY_NOTE);
    else if (ro) notes.push(READONLY_NOTE);
    if (state.truncated) notes.push("Too many different values to list. Use a condition or Search.");
    if (state.opaque) notes.push("This column has a filter this editor shows but cannot change. Clear it to set a new one.");
    noteEl.textContent = notes.join(" ");
    noteEl.hidden = !notes.length;
    okBtn.disabled = state.truncated || state.opaque || tableRo;
    condApply.disabled = tableRo;
    renderList();
    placeMenu(anchor || v);
    searchEl.focus({ preventScroll: true });
    return true;
  }

  // ---- applying ----
  async function run(label, spec, viaView) {
    if (viaView) {
      await withBusy(label, () => el.shellAction("view-filter", JSON.stringify(spec)));
      closeMenu(true);
      return;
    }
    const d = el.document;
    if (!d || !d.applyEdit) return;
    if (sr.querySelector(".xfb-editing")) await el.shellAction("formula-commit");
    let raw;
    try {
      raw = await withBusy(label, () => d.applyEdit(JSON.stringify(spec)));
    } catch (e) {
      closeMenu(true);
      showAlert(String((e && e.message) || e));
      return;
    }
    // An empty reply is fine (no chrome change); a non-empty one that does not parse is a broken engine payload.
    let patch = null;
    if (raw) {
      try {
        patch = JSON.parse(raw);
      } catch (e) {
        closeMenu(true);
        showAlert(`The filter reply could not be read: ${(e && e.message) || e}`);
        return;
      }
    }
    if (patch && el._ch) applyChromePatch(el._ch, patch);
    closeMenu(true);
    el._tick();
    // The repaint may have replaced what held focus (WebKit does not focus a clicked button, so there is no
    // "previous element" to fall back to): put it on the grid's key target explicitly.
    focusGrid();
    el.dispatchEvent(new CustomEvent("nitro-edit", { bubbles: true, composed: true }));
    el._dT?.touch?.();
  }

  // A table's menu edits the table (`applyTableFilter`), never the sheet's own filter.
  const apply = (label, spec) =>
    state.table !== null
      ? run(label, { command: "applyTableFilter", sheet: state.sheet, table: state.table, colId: state.colId, ...spec }, false)
      : run(label, { command: "applyColumnFilter", sheet: state.sheet, colId: state.colId, ...spec }, isReadonly());

  async function applyOk() {
    if (!state) return;
    const t = query.trim().toLowerCase();
    const vis = visibleItems();
    const values = (t ? vis : state.values).filter((it) => it.checked).map((it) => it.val);
    const blank = state.hasBlanks ? (!t || "(blanks)".includes(t)) && state.blankChecked : true;
    await apply("Filtering…", { blank, values });
  }

  function readCondition() {
    const items = [];
    for (const [op, val] of [[op1, val1], [op2, val2]]) {
      if (op.value && val.value !== "") items.push(toStored(op.value, val.value));
    }
    return { and: q('input[value="and"]').checked, items };
  }

  // ---- events ----
  searchEl.addEventListener("input", () => {
    query = searchEl.value || "";
    renderList();
    const n = visibleItems().length + (blanksShown() ? 1 : 0);
    say(n === 1 ? "1 value matches" : `${n} values match`);
  });

  listEl.addEventListener("change", (e) => {
    const cb = e.target;
    if (!state || !(cb instanceof HTMLInputElement)) return;
    const id = cb.dataset.testid;
    if (id === "autofilter-select-all") {
      for (const it of visibleItems()) it.checked = cb.checked;
      if (blanksShown()) state.blankChecked = cb.checked;
      renderList();
      listEl.querySelector('[data-testid="autofilter-select-all"]')?.focus();
    } else if (id === "autofilter-blanks") {
      state.blankChecked = cb.checked;
      syncSelectAll();
    } else if (cb.dataset.afIdx !== undefined) {
      const it = state.values[Number(cb.dataset.afIdx)];
      if (it) it.checked = cb.checked;
      syncSelectAll();
    }
  });

  const sortBy = (ascending) => {
    if (!state || isReadonly()) return;
    const spec =
      state.table !== null
        ? { command: "sortTable", sheet: state.sheet, table: state.table, colId: state.colId, ascending }
        : { command: "sortRange", sheet: state.sheet, row: state.headerRow, col: state.col, ascending };
    void run(ascending ? "Sorting A to Z…" : "Sorting Z to A…", spec, false);
  };
  sortAscBtn.addEventListener("click", () => sortBy(true));
  sortDescBtn.addEventListener("click", () => sortBy(false));
  clearBtn.addEventListener("click", () => state && void apply("Clearing filter…", { clear: true }));
  condToggle.addEventListener("click", () => {
    condBox.hidden = !condBox.hidden;
    condToggle.setAttribute("aria-expanded", String(!condBox.hidden));
    if (!condBox.hidden) val1.focus();
  });
  condApply.addEventListener("click", () => {
    if (!state) return;
    const custom = readCondition();
    if (!custom.items.length) {
      say("Enter a value to filter by");
      val1.focus();
      return;
    }
    void apply("Filtering…", { custom });
  });
  okBtn.addEventListener("click", () => void applyOk());
  cancelBtn.addEventListener("click", () => closeMenu(true));

  const focusables = () =>
    [...menu.querySelectorAll("button,input,select")].filter((n) => !n.disabled && !n.closest("[hidden]") && n.type !== "hidden");
  menu.addEventListener("keydown", (e) => {
    // Every key pressed in the menu is the menu's. The sheet behind it took them too: text typed in the search box replaced
    // the column's header cell, and Tab moved the active cell.
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      closeMenu(true);
    } else if (e.key === "Tab") {
      const f = focusables();
      const at = f.indexOf(e.composedPath()[0]);
      if (e.shiftKey && at <= 0) {
        e.preventDefault();
        f[f.length - 1]?.focus();
      } else if (!e.shiftKey && at === f.length - 1) {
        e.preventDefault();
        f[0]?.focus();
      }
    } else if (e.key === "Enter") {
      const t = e.composedPath()[0];
      if (t instanceof HTMLButtonElement) return; // a focused button activates itself
      e.preventDefault();
      if (condBox.contains(t)) condApply.click();
      else void applyOk();
    } else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && listEl.contains(e.composedPath()[0])) {
      const boxes = [...listEl.querySelectorAll("input")];
      const at = boxes.indexOf(e.composedPath()[0]);
      const next = boxes[at + (e.key === "ArrowDown" ? 1 : -1)];
      if (next) {
        e.preventDefault();
        next.focus();
      }
    } else if (e.key === "ArrowDown" && e.composedPath()[0] === searchEl) {
      e.preventDefault();
      listEl.querySelector("input")?.focus();
    }
  });

  const ac = new AbortController();
  const listen = (target, type, fn, capture = false) => target.addEventListener(type, fn, { capture, signal: ac.signal });

  const hitArrow = (e) => e.target?.closest?.(".xg-af, .xg-tb");
  let pressOpened = false; // a pointer press toggled an arrow and its click has not arrived yet
  // Escape closes an open menu wherever focus is, and focus returns to the grid.
  listen(document, "keydown", (e) => {
    if (e.key !== "Escape" || menu.hidden) return;
    e.preventDefault();
    e.stopPropagation();
    closeMenu(true);
  }, true);
  const toggleArrow = (btn) => {
    const key = arrowKey(btn);
    if (!menu.hidden && openKey === key) closeMenu(false);
    else openMenu(arrowMenuArg(key), btn).catch((err) => el._emitError(err));
  };
  // A real press repaints the grid and replaces the arrow before the button is released, so pointerup and click land
  // on the grid, not the arrow (#1188): the press decides. A click that did hit an arrow (keyboard or script, no
  // pointer: detail 0) toggles it as well.
  listen(v, "pointerdown", (e) => {
    const btn = e.button === 0 && hitArrow(e);
    if (!btn) return;
    e.preventDefault();
    e.stopPropagation();
    pressOpened = true;
    toggleArrow(btn);
  }, true);
  listen(v, "pointerup", (e) => {
    if (e.button === 0 && hitArrow(e)) {
      e.preventDefault();
      e.stopPropagation();
    }
  }, true);
  // WebKit and Firefox still move focus to the grid on the press's mousedown (cancelling pointerdown does not stop
  // that), which can land after the menu took focus: the click that ends the press puts it back on the menu.
  listen(v, "click", (e) => {
    if (pressOpened && e.detail > 0) {
      pressOpened = false;
      if (!menu.hidden) searchEl.focus({ preventScroll: true });
    }
    const btn = hitArrow(e);
    if (!btn) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.detail === 0) toggleArrow(btn);
  }, true);

  // Alt+Down on a header cell opens that column's menu.
  listen(sr, "keydown", (e) => {
    if (!(e.altKey && e.key === "ArrowDown") || e.ctrlKey || e.metaKey || e.shiftKey) return;
    const root = sr.querySelector(".xg-root");
    if (!menu.hidden || (root?.dataset.af !== "1" && !root?.querySelector(".xg-tb"))) return;
    if (sr.querySelector(".xfb-editing")) return;
    void (async () => {
      const probe = await hostAction(el, "host-autofilter-menu", "active");
      if (!probe || probe.colId === undefined) return;
      if (probe.table !== undefined) {
        const key = `t${probe.table}:${probe.colId}`;
        await openMenu(arrowMenuArg(key), root.querySelector(arrowSelector(key)) || v);
        return;
      }
      const btn = root.querySelector(`.xg-af[data-af-col="${probe.colId}"]`);
      await openMenu(probe.colId, btn || v);
    })().catch((err) => el._emitError(err));
    e.preventDefault();
  }, true);

  listen(document, "pointerdown", (e) => {
    if (menu.hidden) return;
    const path = e.composedPath ? e.composedPath() : [];
    if (path.some((n) => n === menu || n?.classList?.contains?.("xg-af") || n?.classList?.contains?.("xg-tb"))) return;
    closeMenu(false);
  });

  // ---- commands: Custom Sort dialog, refusals, read-only ----
  const inner = el.shellAction.bind(el);
  const READ_ONLY_CMDS = /^data\.(sort-asc|sort-desc|sort-custom|filter|filter-clear|filter-reapply)$/;
  el.shellAction = async (op, arg) => {
    if (op !== "cmd" || !/^data\./.test(arg)) return inner(op, arg);
    if (isReadonly() && READ_ONLY_CMDS.test(arg)) {
      showAlert(
        arg.startsWith("data.sort")
          ? "This document is open read-only, so it cannot be sorted. Open it for editing to sort."
          : "This document is open read-only, so the filter cannot be switched on or off. Existing filter arrows still work.",
      );
      return {};
    }
    if (arg === "data.sort-custom") {
      try {
        const sort = await import("./autofilter-sort.js");
        await sort.open(el, { hostAction, showAlert, withBusy, focusGrid });
      } catch (e) {
        showAlert(String((e && e.message) || e));
      }
      return {};
    }
    try {
      return await withBusy(arg.startsWith("data.sort") ? "Sorting…" : "Filtering…", () => inner(op, arg));
    } catch (e) {
      if (e && (e.code === "sort_failed" || e.code === "filter_failed")) {
        showAlert(e.message);
        return {};
      }
      throw e;
    }
  };

  el._afClose = () => closeMenu(false);
  el._detachAf = () => {
    ac.abort();
    el.shellAction = inner;
    menu.remove();
    alertDlg?.remove();
    st.remove();
    el._afAttached = 0;
  };
}
