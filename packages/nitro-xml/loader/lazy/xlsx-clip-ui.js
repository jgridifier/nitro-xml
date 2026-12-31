// SPDX-License-Identifier: MIT
// What the xlsx clipboard and the drag-move show (lazy: off the eager budget): the message of a refused paste or move,
// the "There's already data here" question of a drop onto cells, and the Paste Options button that follows a paste.
// The engine owns every rule (what a paste brings, what a move refuses); this file draws.
import { cleanMessage, focusGrid, openDialog } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const STYLE = `
.xg-po{position:fixed;z-index:20;display:flex;flex-direction:column;align-items:flex-start;gap:2px;font:var(--t-md,var(--nx-text-md,13px))/1.3 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif))}
.xg-po>button{height:22px;padding:0 4px;display:flex;align-items:center;gap:2px;color:var(--fg,var(--nx-ink,#242424));background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border:1px solid var(--bd,var(--nx-border,#8a8886));border-radius:var(--r,var(--nx-radius,4px));cursor:pointer}
.xg-po>button:focus-visible,.xg-po [role=menuitemradio]:focus-visible{outline:2px solid var(--acc,var(--nx-accent,#107c41));outline-offset:1px}
.xg-po [role=menu]{min-width:230px;padding:4px 0;color:var(--fg,var(--nx-ink,#242424));background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r2,var(--nx-radius-lg,6px));box-shadow:var(--sh4,var(--nx-elev-4,0 8px 24px rgba(0,0,0,.28)))}
.xg-po [role=menuitemradio]{display:flex;align-items:center;gap:6px;width:100%;padding:4px 10px 4px 6px;border:0;background:none;color:inherit;font:inherit;text-align:left;cursor:pointer}
.xg-po [role=menuitemradio]:hover{background:var(--nx-bg-subtle,var(--bg,#f3f2f1))}
.xg-po [role=menuitemradio] .tick{display:inline-block;width:14px;text-align:center}
.xg-po [role=menuitemradio] u{text-decoration:underline}
.xg-po [hidden]{display:none!important}
.nx-move-tip{position:fixed;z-index:12;pointer-events:none;background:rgba(32,32,32,.88);color:#fff;font:600 11px/1.2 system-ui,sans-serif;padding:3px 7px;border-radius:3px;white-space:nowrap;box-shadow:0 2px 6px rgba(0,0,0,.22)}
.nx-move-target{position:fixed;z-index:11;pointer-events:none;box-sizing:border-box;border:2px solid var(--xve-selection-border,#217346);background:rgba(33,115,70,.08)}
.nx-move-target[data-copy]{border-style:dashed}
.nx-move-cur,.nx-move-cur *{cursor:move!important}
`;

const addStyle = (sr) => {
  if (sr.querySelector("style[data-xg-clip]")) return;
  const st = document.createElement("style");
  st.dataset.xgClip = "";
  st.textContent = STYLE;
  sr.appendChild(st);
};

export const injectStyle = (el) => addStyle(el.shadowRoot);

/** A refused paste or move says why in a message box, and reaches the host as an `error` event. */
export async function showRefusal(el, err, title) {
  el._emitError(err);
  await alertBox(el, title, cleanMessage(err));
}

/** "There's already data here. Do you want to replace it?" Resolves true on OK, false on Cancel or Escape. */
export async function confirmReplace(el, title) {
  addStyle(el.shadowRoot);
  let ok = false;
  const { dlg, done } = openDialog(el, {
    testid: "clip-replace",
    title,
    html: `<p data-testid="clip-replace-text" role="alert">There's already data here. Do you want to replace it?</p><div class="foot"><button type="button" class="ok" data-testid="clip-replace-ok">OK</button><button type="button" data-testid="clip-replace-cancel">Cancel</button></div>`,
  });
  dlg.querySelector("[data-testid=clip-replace-ok]").addEventListener("click", () => {
    ok = true;
    dlg.close();
  });
  dlg.querySelector("[data-testid=clip-replace-cancel]").addEventListener("click", () => dlg.close());
  dlg.querySelector("[data-testid=clip-replace-ok]").focus();
  await done;
  return ok;
}

// Excel's Paste Options, in its order, with its accelerator letters. `mode` is the host's name for the paste.
const OPTIONS = [
  ["all", "Paste (keep source formatting)", "p", "P"],
  ["formulas", "Formulas", "f", "F"],
  ["formulasNumberFormats", "Formulas and number formatting", "o", "O"],
  ["noBorders", "No borders", "b", "B"],
  ["columnWidths", "Keep source column widths", "w", "W"],
  ["transpose", "Transpose", "t", "T"],
  ["values", "Values", "v", "V"],
  ["valuesNumberFormats", "Values and number formatting", "a", "A"],
  ["valuesSourceFormats", "Values and source formatting", "e", "E"],
  ["formats", "Formatting", "r", "R"],
  ["link", "Paste link", "n", "N"],
];

/**
 * The Paste Options button at the bottom-right of the pasted range. `info` is `{ range: {r0,c0,r1,c1}, mode, modes }`
 * (`modes`: the options this paste can be re-done as); `choose(mode)` re-does the paste and resolves to the new
 * `info`, or to null when it was refused (the paste is as it was). The button hides on an edit, typing or Escape (the
 * caller hides it for edits); pressing and releasing Ctrl alone opens the options, and a letter picks one.
 */
export function showPasteOptions(el, info, choose) {
  const sr = el.shadowRoot;
  addStyle(sr);
  hidePasteOptions(el);
  const state = (el._nxPasteOpts = { box: null, watch: null, off: new AbortController(), info });
  const box = document.createElement("div");
  box.className = "xg-po";
  box.dataset.nxUi = "";
  box.dataset.testid = "paste-options-box";
  const btn = document.createElement("button");
  btn.type = "button";
  btn.dataset.testid = "paste-options";
  btn.setAttribute("aria-label", "Paste Options (Ctrl)");
  btn.setAttribute("aria-haspopup", "menu");
  btn.setAttribute("aria-expanded", "false");
  btn.title = "Paste Options (Ctrl)";
  btn.innerHTML = '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><rect x="3" y="3" width="10" height="11" rx="1" fill="none" stroke="currentColor"/><path d="M6 3V2h4v1" fill="none" stroke="currentColor"/></svg><svg viewBox="0 0 8 8" width="8" height="8" aria-hidden="true"><path d="M1 2.5l3 3 3-3z" fill="currentColor"/></svg>';
  box.appendChild(btn);
  sr.appendChild(box);
  state.box = box;

  const place = () => {
    const grid = el._nxGridSel;
    const r = grid && grid.rangeBox(state.info.range);
    // The pasted range may be scrolled out of view: the button waits where it was (hidden) until it is back.
    const vr = sr.querySelector(".v").getBoundingClientRect();
    const inside = !!r && r.right > vr.left && r.right < vr.right + 1 && r.bottom > vr.top && r.bottom < vr.bottom + 1;
    box.hidden = !inside;
    if (inside) {
      box.style.left = `${Math.round(r.right + 3)}px`;
      box.style.top = `${Math.round(r.bottom + 3)}px`;
    }
  };
  state.watch = new MutationObserver(place);
  state.watch.observe(sr, { childList: true, subtree: true, attributes: true, attributeFilter: ["style"] });
  place();

  const closeMenu = () => {
    const menu = box.querySelector("[role=menu]");
    if (!menu) return false;
    menu.remove();
    btn.setAttribute("aria-expanded", "false");
    return true;
  };
  const pick = async (mode) => {
    closeMenu();
    // The menu item that had focus is gone: keys (Ctrl+Z, Escape) belong to the grid again.
    focusGrid(el);
    try {
      const next = await choose(mode);
      if (next) showPasteOptions(el, next, choose);
    } catch (e) {
      hidePasteOptions(el);
      throw e;
    }
  };
  const openMenu = () => {
    closeMenu();
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    menu.dataset.testid = "paste-options-menu";
    menu.setAttribute("aria-label", "Paste Options");
    for (const [mode, label, key, shown] of OPTIONS) {
      if (!state.info.modes.includes(mode)) continue;
      const item = document.createElement("button");
      item.type = "button";
      item.setAttribute("role", "menuitemradio");
      item.setAttribute("aria-checked", String(mode === state.info.mode));
      item.setAttribute("aria-keyshortcuts", shown);
      item.dataset.testid = `paste-option-${mode}`;
      item.dataset.key = key;
      item.innerHTML = `<span class="tick">${mode === state.info.mode ? "●" : ""}</span>`;
      item.append(`${label} (`);
      const u = document.createElement("u");
      u.textContent = shown;
      item.append(u, ")");
      item.addEventListener("click", () => void pick(mode).catch((e) => el._emitError(e)));
      menu.appendChild(item);
    }
    menu.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") {
        hidePasteOptions(el);
        focusGrid(el);
        return;
      }
      const items = [...menu.querySelectorAll("[role=menuitemradio]")];
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const at = items.indexOf(menu.getRootNode().activeElement);
        items[(at + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length].focus();
        return;
      }
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const hit = items.find((i) => i.dataset.key === e.key.toLowerCase());
      if (hit) {
        e.preventDefault();
        hit.click();
      }
    });
    box.appendChild(menu);
    btn.setAttribute("aria-expanded", "true");
    (menu.querySelector("[aria-checked=true]") || menu.querySelector("[role=menuitemradio]")).focus();
  };
  btn.addEventListener("click", () => (box.querySelector("[role=menu]") ? closeMenu() : openMenu()));

  // Typing, F2 and Delete start an edit: the button goes, as in Excel. Escape ends it from anywhere. Ctrl pressed and
  // released on its own opens the options (Ctrl+V and every other chord leave them alone).
  let ctrlAlone = false;
  const signal = state.off.signal;
  sr.addEventListener(
    "keydown",
    (e) => {
      if (e.composedPath().includes(box)) return;
      if (e.key === "Control") {
        ctrlAlone = !e.repeat;
        return;
      }
      ctrlAlone = false;
      if (e.key === "Escape") return void hidePasteOptions(el);
      const edits = e.key === "F2" || e.key === "Delete" || e.key === "Backspace" || (!e.ctrlKey && !e.metaKey && !e.altKey && [...e.key].length === 1);
      if (edits) hidePasteOptions(el);
    },
    { capture: true, signal },
  );
  sr.addEventListener(
    "keyup",
    (e) => {
      if (e.key === "Control" && ctrlAlone && state.box === box && !box.hidden) {
        ctrlAlone = false;
        openMenu();
      }
    },
    { capture: true, signal },
  );
  return box;
}

export function hidePasteOptions(el) {
  const state = el._nxPasteOpts;
  if (!state) return;
  el._nxPasteOpts = null;
  state.off.abort();
  state.watch && state.watch.disconnect();
  state.box && state.box.remove();
}
