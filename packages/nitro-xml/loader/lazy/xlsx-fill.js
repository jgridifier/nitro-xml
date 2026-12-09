// SPDX-License-Identifier: MIT
// The fill handle's Excel behaviours (#1194), lazy: off the eager budget. The engine owns every rule (the patterns a
// drag continues, how far a double-click fills, what each Auto Fill Option writes, the Series dialog's maths, and
// whether a fill can still be re-done): this file asks it through `host-fill-*` ops and draws the Auto Fill Options
// button and the Series dialog.
import { hostAction } from "./autofilter.js";
import { applyChromePatch } from "./chrome-patch.js";
import { cleanMessage, edited, focusGrid, openDialog } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const STYLE = `
.xg-fo{position:fixed;z-index:20;display:flex;flex-direction:column;align-items:flex-start;gap:2px;font:var(--t-md,var(--nx-text-md,13px))/1.3 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif))}
.xg-fo>button{width:22px;height:22px;padding:0;display:grid;place-items:center;color:var(--fg,var(--nx-ink,#242424));background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border:1px solid var(--bd,var(--nx-border,#8a8886));border-radius:var(--r,var(--nx-radius,4px));cursor:pointer}
.xg-fo>button:focus-visible,.xg-fo [role=menuitemradio]:focus-visible{outline:2px solid var(--acc,var(--nx-accent,#107c41));outline-offset:1px}
.xg-fo [role=menu]{min-width:190px;padding:4px 0;color:var(--fg,var(--nx-ink,#242424));background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r2,var(--nx-radius-lg,6px));box-shadow:var(--sh4,var(--nx-elev-4,0 8px 24px rgba(0,0,0,.28)))}
.xg-fo [role=menuitemradio]{display:flex;align-items:center;gap:6px;width:100%;padding:4px 10px 4px 6px;border:0;background:none;color:inherit;font:inherit;text-align:left;cursor:pointer}
.xg-fo [role=menuitemradio]:hover{background:var(--nx-bg-subtle,var(--bg,#f3f2f1))}
.xg-fo [role=menuitemradio] .tick{display:inline-block;width:14px;text-align:center}
.xg-fo [hidden]{display:none!important}
.xg-fs{width:min(420px,calc(100vw - 24px))}
.xg-fs fieldset{margin:0 0 8px;padding:6px 10px 8px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px))}
.xg-fs legend{padding:0 4px}
.xg-fs fieldset label{display:flex;align-items:center;gap:6px;padding:1px 0}
.xg-fs .vals{display:grid;grid-template-columns:auto 1fr;gap:6px 10px;align-items:center;margin-bottom:4px}
.xg-fs .vals label{display:contents}
.xg-fs :is(input[type=radio]):focus-visible{outline:2px solid var(--acc,var(--nx-accent,#107c41));outline-offset:1px}
.xg-fs fieldset:disabled,.xg-fs fieldset:disabled label{color:var(--mut,var(--nx-ink-muted,#605e5c))}
`;

// Excel's menu, in its order. `mode` is the engine's name for it.
const OPTIONS = [
  ["copy", "Copy Cells"],
  ["series", "Fill Series"],
  ["formats", "Fill Formatting Only"],
  ["noformats", "Fill Without Formatting"],
];

const addStyle = (sr) => {
  if (sr.querySelector("style[data-xg-fill]")) return;
  const st = document.createElement("style");
  st.dataset.xgFill = "";
  st.textContent = STYLE;
  sr.appendChild(st);
};

/** Result of an engine fill op on screen: its chrome patch, the new selection, a repaint, and "something was edited". */
async function adopt(el, res) {
  if ((res.h != null || res.hf != null) && el._ch) applyChromePatch(el._ch, res);
  if (el._nxGridSel) await el._nxGridSel.afterGoto(res);
  edited(el);
}

/** The Series dialog (Home > Fill > Series...). Resolves when it closes. */
export async function openSeries(el) {
  addStyle(el.shadowRoot);
  const grid = el._nxGridSel;
  if (grid) await grid.settled();
  const refs = grid ? grid.getRangeRefs() : [];
  if (refs.length !== 1) {
    await alertBox(el, "Series", "That command cannot be used on multiple selections.");
    return;
  }
  // Excel offers Rows for a selection that is a single row, else Columns.
  const m = /^([A-Z]+)(\d+)(?::([A-Z]+)(\d+))?$/.exec(refs[0]);
  const oneRow = !!m && (m[3] === undefined ? false : m[2] === m[4] && m[1] !== m[3]);
  const radio = (name, v, label, checked) =>
    `<label><input type="radio" name="fs-${name}" value="${v}" data-testid="fs-${name}-${v}"${checked ? " checked" : ""}>${label}</label>`;
  const { dlg, done } = openDialog(el, {
    testid: "fill-series-dialog",
    title: "Series",
    html: `<fieldset><legend>Series in</legend>${radio("axis", "rows", "Rows", oneRow)}${radio("axis", "columns", "Columns", !oneRow)}</fieldset>
<fieldset><legend>Type</legend>${radio("type", "linear", "Linear", true)}${radio("type", "growth", "Growth", false)}${radio("type", "date", "Date", false)}</fieldset>
<fieldset class="unit" data-testid="fs-units" disabled aria-label="Date unit"><legend>Date unit</legend>${radio("unit", "day", "Day", true)}${radio("unit", "weekday", "Weekday", false)}${radio("unit", "month", "Month", false)}${radio("unit", "year", "Year", false)}</fieldset>
<div class="vals"><label>Step value:<input type="text" value="1" data-testid="fs-step" aria-label="Step value"></label><label>Stop value:<input type="text" value="" data-testid="fs-stop" aria-label="Stop value"></label></div>
<p class="err" role="alert" data-testid="fs-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="fs-ok">OK</button><button type="button" data-testid="fs-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-fs");
  const pick = (name) => dlg.querySelector(`input[name=fs-${name}]:checked`).value;
  const units = dlg.querySelector("[data-testid=fs-units]");
  const sync = () => {
    units.disabled = pick("type") !== "date";
  };
  dlg.querySelectorAll("input[name=fs-type]").forEach((r) => r.addEventListener("change", sync));
  const err = dlg.querySelector("[data-testid=fs-error]");
  dlg.querySelector("[data-testid=fs-cancel]").addEventListener("click", () => dlg.close());
  dlg.querySelector(".ok").addEventListener("click", async () => {
    err.textContent = "";
    const type = pick("type");
    const stepText = dlg.querySelector("[data-testid=fs-step]").value.trim();
    const step = stepText === "" ? NaN : Number(stepText);
    if (!Number.isFinite(step)) {
      err.textContent = "The step value must be a number.";
      return;
    }
    const stop = dlg.querySelector("[data-testid=fs-stop]").value.trim();
    const spec = { axis: pick("axis"), type, step, stop: stop === "" ? null : stop };
    if (type === "date") spec.dateUnit = pick("unit");
    try {
      const res = await hostAction(el, "host-fill-series", JSON.stringify(spec));
      await adopt(el, res);
    } catch (e) {
      // Excel keeps the dialog open; the engine's sentence says what to change.
      err.textContent = cleanMessage(e);
      return;
    }
    dlg.close();
  });
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      dlg.querySelector(".ok").click();
    }
  });
  dlg.querySelector("input[name=fs-axis]:checked").focus();
  await done;
}

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxFillAttached) return;
  el._nxFillAttached = 1;
  addStyle(sr);

  /** Box of the selection's fill handle as drawn (the overlay's while a selection is live, else the engine's). */
  const handleBox = () => {
    for (const q of [".nx-sel-handle", ".xg-handle"]) {
      for (const h of sr.querySelectorAll(q)) {
        const r = h.getBoundingClientRect();
        if (r.width && r.height) return r;
      }
    }
    return null;
  };
  const onHandle = (x, y) => {
    const r = handleBox();
    return !!r && x >= r.left - 4 && x <= r.right + 4 && y >= r.top - 4 && y <= r.bottom + 4;
  };

  // ---- Auto Fill Options button ----
  let box = null; // .xg-fo wrapper: the button and, when open, its menu
  let mode = "series";
  let watch = null;
  const place = () => {
    if (!box) return;
    const r = handleBox();
    box.hidden = !r;
    if (r) {
      box.style.left = `${Math.round(r.right + 3)}px`;
      box.style.top = `${Math.round(r.bottom + 3)}px`;
    }
  };
  const hide = () => {
    if (!box) return;
    watch && watch.disconnect();
    watch = null;
    box.remove();
    box = null;
  };
  const closeMenu = () => {
    const menu = box && box.querySelector("[role=menu]");
    if (!menu) return;
    menu.remove();
    box.querySelector("button").setAttribute("aria-expanded", "false");
  };
  const report = (e) => el._emitError(e);
  const choose = async (picked) => {
    closeMenu();
    try {
      const res = await hostAction(el, "host-fill-option", picked);
      await adopt(el, res);
      show(res.fill);
      // The menu item that had focus is gone: keys (Ctrl+Z, Escape) belong to the grid again.
      focusGrid(el);
    } catch (e) {
      hide();
      await alertBox(el, "Auto Fill Options", cleanMessage(e));
    }
  };
  const openMenu = () => {
    const btn = box.querySelector("button");
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    menu.dataset.testid = "fill-options-menu";
    menu.setAttribute("aria-label", "Auto Fill Options");
    for (const [m, label] of OPTIONS) {
      const item = document.createElement("button");
      item.type = "button";
      item.setAttribute("role", "menuitemradio");
      item.setAttribute("aria-checked", String(m === mode));
      item.dataset.testid = `fill-option-${m}`;
      item.innerHTML = `<span class="tick">${m === mode ? "●" : ""}</span>`;
      item.append(label);
      item.addEventListener("click", () => void choose(m).catch(report));
      menu.appendChild(item);
    }
    menu.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        closeMenu();
        btn.focus();
        return;
      }
      if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
      e.preventDefault();
      const items = [...menu.querySelectorAll("[role=menuitemradio]")];
      const at = items.indexOf(menu.getRootNode().activeElement);
      items[(at + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length].focus();
    });
    box.appendChild(menu);
    btn.setAttribute("aria-expanded", "true");
    menu.querySelector("[aria-checked=true]").focus();
  };
  function show(fill) {
    if (!fill) return hide();
    mode = fill.mode;
    if (!box) {
      box = document.createElement("div");
      box.className = "xg-fo";
      box.dataset.nxUi = "";
      const btn = document.createElement("button");
      btn.type = "button";
      btn.dataset.testid = "fill-options";
      btn.setAttribute("aria-label", "Auto Fill Options");
      btn.setAttribute("aria-haspopup", "menu");
      btn.setAttribute("aria-expanded", "false");
      btn.title = "Auto Fill Options";
      btn.innerHTML = '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><rect x="2" y="2" width="9" height="9" rx="1" fill="none" stroke="currentColor"/><path d="M6 12.5l2.5 2.5 2.5-2.5z" fill="currentColor"/></svg>';
      btn.addEventListener("click", () => (box.querySelector("[role=menu]") ? closeMenu() : openMenu()));
      box.appendChild(btn);
      sr.appendChild(box);
      watch = new MutationObserver(place);
      watch.observe(sr, { childList: true, subtree: true, attributes: true, attributeFilter: ["style"] });
    }
    place();
  }
  // Asking the engine about the fill first lets it finish the release it was sent; the frame that release made is
  // the engine's to hand over at the next tick, so make sure one runs and the dirty tracker looks again.
  const nudge = () => {
    if (el.document) el.document._nxPainted = 0;
    el._tick();
    el._dT?.touch?.();
  };
  // The engine decides whether the button still belongs to the sheet (nothing edited, selected or typed since).
  const recheck = async () => {
    if (!box) return;
    const res = await hostAction(el, "host-fill-last");
    show(res.fill);
  };
  const recheckSoon = () => void recheck().catch(report);

  let downOnHandle = false;
  v.addEventListener("pointerdown", (e) => {
    downOnHandle = e.button === 0 && onHandle(e.clientX, e.clientY);
  }, true);
  // Bubble phase: the viewer's own listener has queued the release for the engine by the time this asks about the fill.
  window.addEventListener("pointerup", () => {
    if (downOnHandle) {
      downOnHandle = false;
      void hostAction(el, "host-fill-last").then((res) => { nudge(); show(res.fill); }).catch(report);
    } else recheckSoon();
  });
  // Escape ends the options from anywhere (focus may sit on the document after the menu closes).
  document.addEventListener("keydown", (e) => {
    if (box && e.key === "Escape" && !e.composedPath().some((n) => n.getAttribute && n.getAttribute("role") === "menu")) hide();
  }, true);
  sr.addEventListener("keydown", (e) => {
    if (!box || e.key === "Escape") return;
    if (e.composedPath().includes(box)) return;
    // Any other key is an edit or a move of the selection; the engine says which, once it has the key.
    queueMicrotask(() => setTimeout(recheckSoon, 0));
  }, true);
  for (const type of ["nitro-edit", "nitro-selectionchange"]) el.addEventListener(type, recheckSoon);
  document.addEventListener("pointerdown", (e) => {
    if (box && !e.composedPath().includes(box) && !sr.contains(e.target) && e.target !== el) hide();
  }, true);

  // ---- double-click on the fill handle (called by the input proxy before it opens the cell editor) ----
  const doubleClick = async () => {
    const grid = el._nxGridSel;
    if (grid) await grid.settled();
    try {
      const res = await hostAction(el, "host-fill-doubleclick");
      await adopt(el, res);
      show(res.fill);
    } catch (e) {
      // Excel does nothing here; a toast says why (no data next to the selection, or the data ends there).
      if (grid) grid.toast(cleanMessage(e));
      else throw e;
    }
  };
  el._nxFill = {
    /** True when the double-click landed on the fill handle (it fills; it does not edit the cell). */
    dblclick: (e) => {
      if (el._readonly !== false || !onHandle(e.clientX, e.clientY)) return false;
      void doubleClick().catch(report);
      return true;
    },
  };

  // ---- Home > Fill > Series... ----
  const inner = el.shellAction.bind(el);
  el.shellAction = async (op, arg = "") => {
    if (op === "cmd" && arg === "home.fill-series") {
      if (el._readonly === false && !sr.querySelector(".xg-edit, .xfb-editing")) await openSeries(el);
      return { ui: null };
    }
    return inner(op, arg);
  };
}
