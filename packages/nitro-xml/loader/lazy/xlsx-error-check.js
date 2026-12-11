// SPDX-License-Identifier: MIT
// Error checking's smart tag (#1262), lazy: off the eager budget. The engine owns every decision (which cells are
// flagged, what the menu says, what a fix does, the ignored list); this file draws the "!" button beside the active
// flagged cell, its hover tip and its menu, and relays the pick. The check is a read-only `host-error-check` shell
// op on the `cell-text` worker channel (it neither marks the document dirty nor forces a repaint); a fix is
// `error-check-fix` (not `host-`: the worker keeps the document clean after every `host-` op), an edit like any other.
import { hostAction } from "./autofilter.js";
import { applyChromePatch } from "./chrome-patch.js";
import { cleanMessage, edited } from "./xlsx-dialog-kit.js";

const STYLE = `
.nx-ec-btn{position:absolute;z-index:7;box-sizing:border-box;margin:0;padding:0;display:none;align-items:center;justify-content:center;border:1px solid #b78a00;border-radius:2px;background:#ffd34d;color:#4a3500;font:700 12px/1 system-ui,sans-serif;cursor:default}
.nx-ec-btn:hover,.nx-ec-btn[aria-expanded=true]{background:#ffc400}
.nx-ec-tip{position:absolute;z-index:8;display:none;max-width:260px;box-sizing:border-box;padding:5px 8px;background:var(--nx-tip-bg,#ffffe1);color:var(--nx-tip-ink,#222);border:1px solid var(--nx-border-strong,var(--nx-border,#767676));border-radius:var(--nx-radius,2px);box-shadow:var(--nx-elev-2,0 2px 6px rgba(0,0,0,.2));font:var(--nx-text-sm,12px)/1.35 var(--nx-font-sans,system-ui,sans-serif);pointer-events:none}
.nx-ec-tip b{display:block}
.nx-ec-menu{position:absolute;z-index:9;display:none;box-sizing:border-box;min-width:200px;margin:0;padding:2px 0;background:#fff;color:#222;border:1px solid #8a8a8a;box-shadow:0 3px 8px rgba(0,0,0,.25);font:13px/1.35 system-ui,sans-serif;outline:0}
.nx-ec-head{padding:4px 10px 5px;font-weight:600;border-bottom:1px solid #d6d6d6;margin-bottom:2px;white-space:nowrap}
.nx-ec-menu [role=menuitem]{padding:3px 10px;white-space:nowrap;cursor:default}
.nx-ec-menu [role=menuitem][data-active=true]{background:#cde6d7}
.nx-ec-menu [role=menuitem]:hover{background:#e4f1ea}
.nx-ec-sep{height:1px;margin:3px 0;background:#d6d6d6}
`;

export function attach(el) {
  if (el._nxErrorCheck) {
    el._nxErrorCheckDoc();
    return;
  }
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v) return;
  el._nxErrorCheck = 1;
  const ac = new AbortController();
  const listen = (t, type, fn, opts) => t.addEventListener(type, fn, { ...(opts || {}), signal: ac.signal });

  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const smartTagButton = document.createElement("button");
  smartTagButton.type = "button";
  smartTagButton.className = "nx-ec-btn";
  smartTagButton.dataset.nxUi = "";
  smartTagButton.dataset.testid = "error-smart-tag";
  smartTagButton.tabIndex = -1;
  smartTagButton.textContent = "!";
  smartTagButton.setAttribute("aria-haspopup", "menu");
  smartTagButton.setAttribute("aria-expanded", "false");
  const hoverTip = document.createElement("div");
  hoverTip.className = "nx-ec-tip";
  hoverTip.dataset.testid = "error-tip";
  // Like the menu, the tooltip role is set only while the tip shows.
  const errorMenu = document.createElement("div");
  errorMenu.className = "nx-ec-menu";
  errorMenu.dataset.nxUi = "";
  errorMenu.dataset.testid = "error-menu";
  // The menu role is set only while it is open: a permanent empty `[role=menu]` would be the first one found by
  // anything that looks for the open cell menu (the notes test, assistive tech).
  errorMenu.tabIndex = -1;
  v.append(smartTagButton, hoverTip, errorMenu);

  const editable = () => el.readonly === false && !!el._d;
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const rectOf = (n) => {
    const r = n.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? r : null;
  };
  /** Client rect of the active cell: the live overlay when it is up, else the engine's own. */
  const activeBox = () => {
    for (const s of [".nx-sel-active", ".xg-active", ".xg-outline:not([hidden])"]) {
      const n = sr.querySelector(s);
      const r = n && rectOf(n);
      if (r) return r;
    }
    return null;
  };

  /** A read-only shell op, answered on the cell-text channel; resolves to its parsed JSON. */
  const ask = async (op, arg = "") => {
    const d = el._d;
    let raw;
    if (d.handle) raw = d.handle.shellAction(op, arg);
    else raw = (await d._request("cell-text", () => d._worker.postMessage({ type: "cell-text", va: op, arg }))).result;
    return JSON.parse(raw);
  };

  let flagged = null; // { sheet, row, col, finding } of the active cell when it is flagged, else null
  let menuOpen = false;
  let activeItem = 0;
  let sig = "";
  let seq = 0;

  const hideTip = () => {
    hoverTip.style.display = "none";
    hoverTip.removeAttribute("role");
  };
  const closeMenu = (refocus) => {
    if (!menuOpen) return;
    menuOpen = false;
    errorMenu.removeAttribute("role");
    errorMenu.style.display = "none";
    smartTagButton.setAttribute("aria-expanded", "false");
    if (refocus && el._nxpTa) el._nxpTa.focus({ preventScroll: true });
  };
  const hideAll = () => {
    smartTagButton.style.display = "none";
    hideTip();
    closeMenu(false);
  };

  const place = () => {
    const box = activeBox();
    if (!box || !flagged || editing()) return hideAll();
    const vr = v.getBoundingClientRect();
    const left = box.left - vr.left;
    const top = box.top - vr.top;
    const s = Math.max(14, Math.min(20, Math.round(box.height - 2)));
    // Beside the cell, on its left; the first column has no room there, so the button sits inside the cell.
    const x = left - s - 1 >= 0 ? left - s - 1 : left + 1;
    smartTagButton.style.cssText = `display:flex;width:${s}px;height:${s}px;left:${Math.round(x)}px;top:${Math.round(top + (box.height - s) / 2)}px`;
    smartTagButton.setAttribute("aria-label", flagged.finding.heading);
    errorMenu.style.left = Math.round(x) + "px";
    errorMenu.style.top = Math.round(top + (box.height + s) / 2) + "px";
    hoverTip.style.left = Math.round(x + s + 2) + "px";
    hoverTip.style.top = Math.round(top + box.height + 2) + "px";
  };

  const refresh = async () => {
    if (!editable()) return hideAll();
    const box = activeBox();
    if (!box) return hideAll();
    if (editing()) return place();
    const d = el._d;
    const layer = v.querySelector(".nx-sel-layer");
    const next = [Math.round(box.left), Math.round(box.top), Math.round(box.width), Math.round(box.height), d._position && d._position.sheet, d._nxMutGen | 0, layer ? layer.children.length : 0].join();
    if (next === sig) return place();
    sig = next;
    const mine = ++seq;
    let r;
    try {
      r = await ask("host-error-check");
    } catch (e) {
      el._emitError(e);
      return;
    }
    if (mine !== seq) return;
    const same = flagged && r.finding && flagged.row === r.row && flagged.col === r.col && flagged.sheet === r.sheet;
    if (menuOpen && same) return place();
    flagged = r.finding ? r : null;
    if (menuOpen) closeMenu(false);
    place();
  };
  let inflight = Promise.resolve();
  let raf = 0;
  const schedule = () => {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      inflight = refresh();
    });
  };

  // ---- menu ----
  const mark = (i) => {
    const items = [...errorMenu.querySelectorAll("[role=menuitem]")];
    if (!items.length) return;
    activeItem = Math.max(0, Math.min(items.length - 1, i));
    items.forEach((n, k) => n.setAttribute("data-active", String(k === activeItem)));
  };
  const addItem = (action, label) => {
    const n = document.createElement("div");
    n.setAttribute("role", "menuitem");
    n.dataset.testid = "error-menu-item";
    n.dataset.action = action;
    n.textContent = label;
    errorMenu.appendChild(n);
  };
  const openMenu = () => {
    if (!flagged || menuOpen || !editable() || editing()) return;
    const { finding } = flagged;
    errorMenu.textContent = "";
    const head = document.createElement("div");
    head.className = "nx-ec-head";
    head.dataset.testid = "error-menu-heading";
    head.textContent = finding.heading;
    errorMenu.appendChild(head);
    for (const fix of finding.fixes) addItem(fix.id, fix.label);
    // No help page and no options dialog exist here, so neither is offered.
    addItem("ignore", "Ignore Error");
    addItem("editFormula", "Edit in Formula Bar");
    menuOpen = true;
    errorMenu.setAttribute("role", "menu");
    hideTip();
    errorMenu.style.display = "block";
    smartTagButton.setAttribute("aria-expanded", "true");
    place();
    mark(0);
    errorMenu.focus({ preventScroll: true });
  };
  const act = async (action) => {
    const at = flagged;
    closeMenu(true);
    if (!at) return;
    try {
      if (action === "editFormula") {
        await el.shellAction("formula-focus");
        return;
      }
      const patch = await hostAction(el, "error-check-fix",JSON.stringify({ fix: action, row: at.row, col: at.col }));
      if (patch && el._ch) applyChromePatch(el._ch, patch);
      edited(el);
    } catch (e) {
      el._emitError(Object.assign(new Error(cleanMessage(e)), { code: (e && e.code) || "error_check_failed" }));
    }
  };

  listen(smartTagButton, "pointerdown", (e) => {
    e.preventDefault(); // keep focus on the grid
    e.stopPropagation();
  });
  listen(smartTagButton, "click", (e) => {
    e.stopPropagation();
    if (menuOpen) closeMenu(true);
    else openMenu();
  });
  listen(smartTagButton, "pointerenter", () => {
    if (!flagged || menuOpen) return;
    hoverTip.textContent = "";
    const b = document.createElement("b");
    b.textContent = flagged.finding.heading;
    hoverTip.append(b, document.createTextNode(flagged.finding.detail));
    hoverTip.setAttribute("role", "tooltip");
    hoverTip.style.display = "block";
  });
  listen(smartTagButton, "pointerleave", hideTip);
  listen(errorMenu, "pointerdown", (e) => {
    e.preventDefault();
    e.stopPropagation();
  });
  listen(errorMenu, "click", (e) => {
    const n = e.target.closest("[role=menuitem]");
    if (n) void act(n.dataset.action);
  });
  listen(errorMenu, "keydown", (e) => {
    const k = e.key;
    const items = errorMenu.querySelectorAll("[role=menuitem]");
    if (k === "ArrowDown") mark((activeItem + 1) % items.length);
    else if (k === "ArrowUp") mark((activeItem + items.length - 1) % items.length);
    else if (k === "Home") mark(0);
    else if (k === "End") mark(items.length - 1);
    else if (k === "Enter") void act(items[activeItem].dataset.action);
    else if (k === "Escape" || k === "Tab") closeMenu(true);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  listen(errorMenu, "focusout", () => setTimeout(() => menuOpen && sr.activeElement !== errorMenu && closeMenu(false), 0));

  // Alt+Shift+F10 opens the menu of the active flagged cell, before the grid or the shell see the chord.
  const openFromKeyboard = () => void inflight.then(openMenu);
  listen(
    el,
    "keydown",
    (e) => {
      if (e.key !== "F10" || !e.altKey || !e.shiftKey || e.ctrlKey || e.metaKey || menuOpen || !editable() || editing()) return;
      if (!flagged) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      // Settle any query in flight first, so the menu is built for the cell now active.
      openFromKeyboard();
    },
    { capture: true },
  );

  // The ribbon and the shortcut table name the same command.
  const origShell = el.shellAction.bind(el);
  el.shellAction = async (op, arg) => {
    if (op === "cmd" && arg === "formulas.error-menu") {
      if (flagged && !editing()) openFromKeyboard();
      return { ui: null };
    }
    const r = await origShell(op, arg);
    schedule();
    return r;
  };
  listen(v, "pointerup", schedule);
  listen(v, "keyup", schedule);
  listen(v, "wheel", schedule, { passive: true });

  const mo = new MutationObserver(schedule);
  const watch = () => {
    if (el._r) mo.observe(el._r, { childList: true, subtree: true, attributes: true, attributeFilter: ["style", "class", "hidden"] });
    const layer = v.querySelector(".nx-sel-layer");
    if (layer) mo.observe(layer, { childList: true, subtree: true, attributes: true, attributeFilter: ["style", "class"] });
  };
  watch();
  schedule();

  el._nxErrorCheckDetach = () => {
    ac.abort();
    mo.disconnect();
    if (raf) cancelAnimationFrame(raf);
    el.shellAction = origShell;
    st.remove();
    smartTagButton.remove();
    hoverTip.remove();
    errorMenu.remove();
    el._nxErrorCheck = 0;
  };
  // A document swap (reload, mode switch) re-attaches through ha.js: ask again on the new document.
  el._nxErrorCheckDoc = () => {
    sig = "";
    flagged = null;
    schedule();
  };
}
