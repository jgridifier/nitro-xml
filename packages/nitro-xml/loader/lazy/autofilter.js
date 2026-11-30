// SPDX-License-Identifier: MIT
/**
 * Excel AutoFilter dropdown menu (#577). Lazy-loaded on editable/readonly nitro-xlsx;
 * stays completely off the eager loader budget.
 */
import { applyChromePatch } from "./chrome-patch.js";

const STYLE = `
.xg-af-menu{position:fixed;z-index:40;width:248px;max-width:calc(100vw - 16px);padding:6px 0;
  background:var(--ox-bg,var(--xve-popover,#fff));color:var(--ox-fg,var(--xve-popover-foreground,#242424));
  border:1px solid var(--ox-bd,var(--xve-border,#d1d1d1));border-radius:var(--ox-radius,4px);
  box-shadow:0 6px 20px rgba(0,0,0,.22);font:12.5px/1.3 var(--ox-font,var(--xve-font,"Segoe UI",system-ui,sans-serif));
  box-sizing:border-box;user-select:none}
.xg-af-menu[hidden]{display:none}
.xg-af-act{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:8px;width:100%;padding:6px 12px;cursor:pointer;color:inherit}
.xg-af-act:hover:not(:disabled){background:var(--ox-st,var(--xve-secondary,#f3f2f1))}
.xg-af-act:focus-visible{outline:2px solid var(--nx-accent,var(--xve-selection-border,#107c41));outline-offset:-2px}
.xg-af-act:disabled{opacity:.45;cursor:default}
.xg-af-act svg{width:16px;height:16px;flex:none;fill:none;stroke:currentColor;stroke-width:1.6;stroke-linecap:round;stroke-linejoin:round}
.xg-af-act svg .a{stroke:var(--nx-accent,var(--xve-selection-border,#107c41))}
.xg-af-sep{height:1px;margin:4px 0;background:var(--ox-bd,var(--xve-border,#e1dfdd))}
.xg-af-srch{padding:4px 10px 6px}
.xg-af-search{box-sizing:border-box;width:100%;height:26px;padding:0 8px;border:1px solid var(--ox-bd,var(--xve-border,#c8c6c4));
  border-radius:var(--ox-radius,3px);background:var(--ox-bg,var(--xve-popover,#fff));color:inherit;font:inherit}
.xg-af-search:focus{outline:2px solid var(--nx-accent,var(--xve-selection-border,#107c41));outline-offset:-1px}
.xg-af-list{max-height:190px;overflow:auto;margin:0 10px 6px;padding:4px;border:1px solid var(--ox-bd,var(--xve-border,#e1dfdd));
  border-radius:var(--ox-radius,3px);background:var(--ox-bg,var(--xve-popover,#fff))}
.xg-af-item{display:flex;align-items:center;gap:6px;padding:3px 4px;border-radius:2px;cursor:pointer}
.xg-af-item:hover{background:var(--ox-st,var(--xve-secondary,#f3f2f1))}
.xg-af-item input{margin:0;accent-color:var(--nx-accent,var(--xve-selection-border,#107c41));cursor:pointer;flex:none}
.xg-af-item span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1;min-width:0}
.xg-af-empty{padding:8px 6px;opacity:.65;text-align:center}
.xg-af-foot{display:flex;justify-content:flex-end;gap:6px;padding:6px 10px 2px;border-top:1px solid var(--ox-bd,var(--xve-border,#e1dfdd))}
.xg-af-btn{box-sizing:border-box;min-width:64px;height:26px;padding:0 12px;border-radius:var(--ox-radius,3px);
  border:1px solid var(--ox-bd,var(--xve-border,#c8c6c4));background:var(--ox-st,var(--xve-secondary,#f3f2f1));color:inherit;font:inherit;cursor:pointer}
.xg-af-btn:hover:not(:disabled){filter:brightness(.96)}
.xg-af-btn:disabled{opacity:.45;cursor:default}
.xg-af-ok{background:var(--nx-accent,var(--xve-selection-border,#107c41));border-color:transparent;color:var(--nx-accent-contrast,#fff);font-weight:600}
`;

const SORT_ASC_SVG = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 17l3-10 3 10M6 14h4"/><path class="a" d="M17 5v14M14 16l3 3 3-3"/></svg>';
const SORT_DESC_SVG = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 7h6l-6 10h6"/><path class="a" d="M17 5v14M14 16l3 3 3-3"/></svg>';
const CLEAR_SVG = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 5h14l-5.5 6.5V18l-2.5 1.2v-7.7z"/><path class="a" d="M15.5 14.5l5 5M20.5 14.5l-5 5"/></svg>';

function hostAction(el, op, arg = "") {
  const d = el.document;
  if (!d) return Promise.resolve({});
  if (!d._worker || typeof d._request !== "function") return Promise.resolve(d.shellAction(op, arg));
  d._events && d._events.flushNow && d._events.flushNow();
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

  const menu = document.createElement("div");
  menu.className = "xg-popup xg-af-menu";
  menu.setAttribute("role", "dialog");
  menu.setAttribute("data-testid", "autofilter-menu");
  menu.hidden = true;
  menu.innerHTML = `
    <button type="button" class="xg-af-act" data-af-act="sort-asc" data-testid="autofilter-sort-asc">${SORT_ASC_SVG}<span>Sort A to Z</span></button>
    <button type="button" class="xg-af-act" data-af-act="sort-desc" data-testid="autofilter-sort-desc">${SORT_DESC_SVG}<span>Sort Z to A</span></button>
    <button type="button" class="xg-af-act" data-af-act="clear-col" data-testid="autofilter-clear-col">${CLEAR_SVG}<span>Clear Filter</span></button>
    <div class="xg-af-sep" aria-hidden="true"></div>
    <div class="xg-af-srch"><input type="search" class="xg-af-search" placeholder="Search" aria-label="Search values" data-testid="autofilter-search" /></div>
    <div class="xg-af-list" role="group" aria-label="Filter values"></div>
    <div class="xg-af-foot">
      <button type="button" class="xg-af-btn xg-af-ok" data-testid="autofilter-ok">OK</button>
      <button type="button" class="xg-af-btn xg-af-cancel" data-testid="autofilter-cancel">Cancel</button>
    </div>`;
  sr.appendChild(menu);

  const sortAscBtn = menu.querySelector('[data-af-act="sort-asc"]');
  const sortDescBtn = menu.querySelector('[data-af-act="sort-desc"]');
  const clearBtn = menu.querySelector('[data-af-act="clear-col"]');
  const searchEl = menu.querySelector(".xg-af-search");
  const listEl = menu.querySelector(".xg-af-list");
  const okBtn = menu.querySelector(".xg-af-ok");
  const cancelBtn = menu.querySelector(".xg-af-cancel");

  let state = null;
  let openBtn = null;
  let query = "";

  const isReadonly = () => el.readonly !== false;

  const setExpanded = (btn, expanded) => {
    if (btn && btn.isConnected) btn.setAttribute("aria-expanded", String(expanded));
  };

  function closeMenu(focusGrid = false) {
    if (menu.hidden) return;
    menu.hidden = true;
    setExpanded(openBtn, false);
    openBtn = null;
    state = null;
    query = "";
    if (focusGrid) {
      const target = (!isReadonly() && el._nxpTa) || v;
      target && target.focus && target.focus({ preventScroll: true });
    }
  }

  function visibleItems() {
    if (!state) return [];
    const q = query.trim().toLowerCase();
    return state.values.filter((it) => !q || it.val.toLowerCase().includes(q));
  }

  function showBlanksInList() {
    if (!state || !state.hasBlanks) return false;
    const q = query.trim().toLowerCase();
    return !q || "(blanks)".includes(q);
  }

  function syncSelectAll() {
    const allCb = listEl.querySelector('[data-testid="autofilter-select-all"]');
    if (!allCb) return;
    const vis = visibleItems();
    const hasBlanks = showBlanksInList();
    const total = vis.length + (hasBlanks ? 1 : 0);
    const checked = vis.filter((it) => it.checked).length + (hasBlanks && state.blankChecked ? 1 : 0);
    allCb.checked = total > 0 && checked === total;
    allCb.indeterminate = checked > 0 && checked < total;
    allCb.disabled = total === 0;
  }

  function renderList() {
    if (!state) return;
    const vis = visibleItems();
    const hasBlanks = showBlanksInList();
    const frag = document.createDocumentFragment();

    const makeItem = (labelText, checked, attrs, cls = "xg-af-item") => {
      const lbl = document.createElement("label");
      lbl.className = cls;
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = checked;
      for (const [k, val] of Object.entries(attrs)) cb.setAttribute(k, val);
      const span = document.createElement("span");
      span.textContent = labelText;
      lbl.append(cb, span);
      return lbl;
    };

    frag.appendChild(makeItem("(Select All)", false, { "data-testid": "autofilter-select-all" }, "xg-af-item xg-af-all"));
    for (const it of vis) {
      frag.appendChild(
        makeItem(it.val, it.checked, { "data-af-idx": String(it.idx), "data-testid": "autofilter-value" }),
      );
    }
    if (hasBlanks) {
      frag.appendChild(
        makeItem("(Blanks)", state.blankChecked, { "data-testid": "autofilter-blanks" }, "xg-af-item xg-af-blanks"),
      );
    }
    if (!vis.length && !hasBlanks) {
      const empty = document.createElement("div");
      empty.className = "xg-af-empty";
      empty.textContent = "No matching values";
      frag.appendChild(empty);
    }
    listEl.replaceChildren(frag);
    syncSelectAll();
  }

  function placeMenu(btn) {
    const br = btn.getBoundingClientRect();
    menu.style.left = "0px";
    menu.style.top = "0px";
    menu.style.visibility = "hidden";
    menu.hidden = false;
    const origin = menu.getBoundingClientRect();
    const mw = origin.width || 248;
    const mh = origin.height || 320;
    const vw = window.innerWidth || document.documentElement.clientWidth || 1280;
    const vh = window.innerHeight || document.documentElement.clientHeight || 800;
    let left = Math.max(4, Math.min(br.left, vw - mw - 4));
    let top = br.bottom + 2;
    if (top + mh > vh - 4 && br.top - mh - 2 >= 4) {
      top = br.top - mh - 2;
    } else {
      top = Math.max(4, Math.min(top, vh - mh - 4));
    }
    menu.style.left = left - origin.left + "px";
    menu.style.top = top - origin.top + "px";
    menu.style.visibility = "";
  }

  async function openForButton(btn) {
    const colId = Number(btn.dataset.afCol);
    if (!Number.isFinite(colId)) return;
    if (!menu.hidden && openBtn === btn) {
      closeMenu(false);
      return;
    }
    closeMenu(false);
    openBtn = btn;
    setExpanded(btn, true);
    const data = await hostAction(el, "host-autofilter-menu", String(colId));
    if (!el.isConnected || openBtn !== btn || !data || !Array.isArray(data.values)) {
      closeMenu(false);
      return;
    }
    state = {
      sheet: data.sheet | 0,
      colId: data.colId | 0,
      col: data.col | 0,
      headerRow: data.headerRow | 0,
      colLabel: data.colLabel || "",
      headerText: data.headerText || "",
      hasBlanks: !!data.hasBlanks,
      blankChecked: data.blankChecked !== false,
      isFiltered: !!data.isFiltered,
      values: data.values.map((v, idx) => ({ idx, val: String(v.val), checked: v.checked !== false })),
    };
    query = "";
    searchEl.value = "";
    const ro = isReadonly();
    sortAscBtn.disabled = ro;
    sortDescBtn.disabled = ro;
    clearBtn.disabled = ro || !state.isFiltered;
    okBtn.disabled = ro;
    const colTitle = state.headerText || `Column ${state.colLabel}`;
    menu.setAttribute("aria-label", `Filter ${colTitle}`);
    clearBtn.querySelector("span").textContent = state.headerText
      ? `Clear Filter from "${state.headerText}"`
      : "Clear Filter";
    renderList();
    placeMenu(btn);
    searchEl.focus({ preventScroll: true });
  }

  async function runEdit(spec) {
    const d = el.document;
    if (!d || isReadonly() || !d.applyEdit) return;
    if (sr.querySelector(".xfb-editing")) {
      await el.shellAction("formula-commit");
    }
    const raw = await d.applyEdit(JSON.stringify(spec));
    let patch = null;
    try {
      patch = raw && JSON.parse(raw);
    } catch {
      /* chrome payload optional */
    }
    if (patch && el._ch) applyChromePatch(el._ch, patch);
    closeMenu(true);
    el._tick();
    el.dispatchEvent(new CustomEvent("nitro-edit", { bubbles: true, composed: true }));
    el._dT?.touch?.();
  }

  async function applyOk() {
    if (!state || isReadonly()) return closeMenu(true);
    const q = query.trim().toLowerCase();
    const vis = visibleItems();
    const values = (q ? vis : state.values).filter((it) => it.checked).map((it) => it.val);
    const blank = state.hasBlanks
      ? (!q || "(blanks)".includes(q)) && state.blankChecked
      : true;
    await runEdit({
      command: "applyColumnFilter",
      sheet: state.sheet,
      colId: state.colId,
      blank,
      values,
    });
  }

  searchEl.addEventListener("input", () => {
    query = searchEl.value || "";
    renderList();
  });

  listEl.addEventListener("change", (e) => {
    const cb = e.target;
    if (!state || !(cb instanceof HTMLInputElement)) return;
    if (cb.dataset.testid === "autofilter-select-all") {
      const checked = cb.checked;
      for (const it of visibleItems()) it.checked = checked;
      if (showBlanksInList()) state.blankChecked = checked;
      renderList();
      return;
    }
    if (cb.dataset.testid === "autofilter-blanks") {
      state.blankChecked = cb.checked;
      syncSelectAll();
      return;
    }
    if (cb.dataset.afIdx !== undefined) {
      const idx = Number(cb.dataset.afIdx);
      if (state.values[idx]) state.values[idx].checked = cb.checked;
      syncSelectAll();
    }
  });

  sortAscBtn.addEventListener("click", () => {
    if (!state) return;
    void runEdit({ command: "sortRange", sheet: state.sheet, row: state.headerRow, col: state.col, ascending: true });
  });
  sortDescBtn.addEventListener("click", () => {
    if (!state) return;
    void runEdit({ command: "sortRange", sheet: state.sheet, row: state.headerRow, col: state.col, ascending: false });
  });
  clearBtn.addEventListener("click", () => {
    if (!state) return;
    void runEdit({
      command: "applyColumnFilter",
      sheet: state.sheet,
      colId: state.colId,
      blank: true,
      values: state.values.map((it) => it.val),
    });
  });
  okBtn.addEventListener("click", () => void applyOk());
  cancelBtn.addEventListener("click", () => closeMenu(true));

  menu.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeMenu(true);
    } else if (e.key === "Enter" && e.target !== cancelBtn && e.target !== sortAscBtn && e.target !== sortDescBtn && e.target !== clearBtn) {
      e.preventDefault();
      e.stopPropagation();
      void applyOk();
    }
  });

  const ac = new AbortController();
  const listen = (target, type, fn, opts) =>
    target.addEventListener(type, fn, { ...(typeof opts === "boolean" ? { capture: opts } : opts), signal: ac.signal });

  const hitArrow = (e) => e.target?.closest?.(".xg-af");
  listen(
    v,
    "pointerdown",
    (e) => {
      if (e.button === 0 && hitArrow(e)) {
        e.preventDefault();
        e.stopPropagation();
      }
    },
    true,
  );
  listen(
    v,
    "pointerup",
    (e) => {
      if (e.button === 0 && hitArrow(e)) {
        e.preventDefault();
        e.stopPropagation();
      }
    },
    true,
  );
  listen(
    v,
    "click",
    (e) => {
      const btn = hitArrow(e);
      if (!btn) return;
      e.preventDefault();
      e.stopPropagation();
      void openForButton(btn);
    },
    true,
  );

  listen(document, "pointerdown", (e) => {
    if (menu.hidden) return;
    const path = e.composedPath ? e.composedPath() : [];
    if (path.some((n) => n === menu || n?.classList?.contains?.("xg-af"))) return;
    closeMenu(false);
  });

  el._afClose = () => closeMenu(false);
  el._detachAf = () => {
    ac.abort();
    menu.remove();
    st.remove();
    el._afAttached = 0;
  };
}
