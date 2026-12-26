// SPDX-License-Identifier: MIT
// Excel sheet-tab bar editing (#684): + button, double-click rename, drag reorder, right-click menu.
// Thin shell: every change is one `sheet.do:<json>` chrome command, so the Rust core owns the rules
// (name validation, formula refs, hide, colour), the undo step and the save. Loaded lazily with the ribbon.
import { letterKey } from "../menu-letters.js";
import { focused } from "../frame-scope.js";
const SLOP = 5;
const COLORS = ["#C00000", "#FF8C00", "#FFC000", "#92D050", "#00B050", "#00B0F0", "#0070C0", "#7030A0", "#7F7F7F", "#000000"];

/**
 * @param {{ root: HTMLElement, o: any, act: Function, settled: () => Promise<void>, chrome: () => HTMLElement | null, onChange: () => void, signal?: AbortSignal }} k
 *   signal: ends the listeners on the document
 */
export function attachSheetTabs({ root, o, act, settled, chrome, onChange, signal }) {
  const bar = root.querySelector(".shbar");
  const strip = root.querySelector(".sheets");
  if (!bar || !strip) return;
  const writable = () => !!o.edit && !!o.el._d;
  const tabs = () => [...strip.children];
  // A sheet that was just added or picked takes the keyboard, as in Excel, unless it is in a box of the page.
  const toGrid = () => {
    const a = focused(root);
    if (!a || a === document.body || a === o.el || root.contains(a)) (o.el._v || o.el).focus({ preventScroll: true });
  };
  const run = async (spec) => {
    await act("cmd", "sheet.do:" + JSON.stringify(spec));
    onChange();
  };
  // A refused or failed sheet command is told to the person (live note) and to the host (nitro-error).
  const fail = (e) => (note(e && e.message ? e.message : String(e)), o.el._emitError && o.el._emitError(e), false);
  const live = root.querySelector("[data-sheet-live]");
  const note = (m) => live && (live.textContent = m);

  // ---- + button and Shift+F11 ----
  // Excel: + inserts after the active sheet; Shift+F11 (and the ribbon's Insert Sheet) insert before it.
  const active = () => Number(strip.querySelector("[aria-current=true]")?.dataset.g ?? tabs().length - 1);
  // The strip is only current once the last tab activation has landed, so read the active tab after it.
  const insertAfterActive = async () => {
    await settled();
    return run({ op: "addSheet", at: active() + 1 });
  };
  root.querySelector(".shbar [data-sa=add]")?.addEventListener("click", () => writable() && insertAfterActive().then(toGrid, fail));
  // An element that draws its own frame (`o.hosted`) shares the page with the host's content: only its own keys count.
  const mine = (e) => root.isConnected && (!o.hosted || e.composedPath().includes(root));
  // On the document: the grid's keyboard focus may sit outside the ribbon frame (or nowhere).
  document.addEventListener(
    "keydown",
    (e) => {
      if (!mine(e) || !writable() || !e.shiftKey || e.key !== "F11" || e.ctrlKey || e.metaKey || e.altKey) return;
      const t = e.composedPath()[0];
      // Another page field keeps its own keys, and so does a cell being edited; the grid's own input proxy does not.
      if (t && t.matches && t.matches("input, textarea, select, [contenteditable]") && !root.contains(t) && t !== o.el._nxpTa) return;
      if (o.el.shadowRoot?.querySelector(".xg-edit, .xfb-editing")) return;
      e.preventDefault();
      run({ op: "addSheet", at: active() }).catch((err) => (fail(err), o.el._emitError(err)));
    },
    { capture: true, signal },
  );

  // Ctrl+PageUp / Ctrl+PageDown: previous / next sheet (the grid would otherwise scroll).
  document.addEventListener(
    "keydown",
    (e) => {
      if (!mine(e) || !(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey || (e.key !== "PageUp" && e.key !== "PageDown")) return;
      const l = tabs();
      const at = l.findIndex((t) => t.getAttribute("aria-current") === "true");
      const to = l[at + (e.key === "PageUp" ? -1 : 1)];
      e.preventDefault();
      e.stopPropagation();
      to && act("sheet", to.dataset.g);
    },
    { capture: true, signal },
  );

  // Ctrl+S with the keyboard focus on a tab (Tab key or arrows): the tab bar is outside the sheet element, so its shortcuts never see the key.
  strip.addEventListener("keydown", (e) => {
    if (!writable() || !(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey || e.key.toLowerCase() !== "s") return;
    e.preventDefault();
    act("cmd", "file.save").catch(fail);
  });

  // ---- inline rename ----
  let editing = null;
  function rename(tab) {
    if (!writable() || !tab || editing) return;
    const index = Number(tab.dataset.g);
    const before = tab.textContent;
    const input = document.createElement("input");
    input.className = "shn";
    input.value = before;
    input.maxLength = 64;
    input.setAttribute("aria-label", "Sheet name");
    const r = tab.getBoundingClientRect();
    const b = bar.getBoundingClientRect();
    input.style.setProperty("left", r.left - b.left + "px");
    input.style.setProperty("width", Math.max(r.width, 90) + "px");
    const err = document.createElement("div");
    err.className = "shn-err";
    err.setAttribute("role", "alert");
    err.hidden = true;
    bar.append(input, err);
    editing = input;
    input.focus();
    input.select();
    let done = false;
    const close = () => {
      if (done) return;
      done = true;
      editing = null;
      input.remove();
      err.remove();
    };
    const commit = async () => {
      const name = input.value;
      if (name === before) return close();
      try {
        await run({ op: "renameSheet", index, name });
        close();
        toGrid();
      } catch (e) {
        // Keep the box open with the engine's reason (Excel's name rules live in Rust).
        err.textContent = e && e.message ? e.message : String(e);
        err.hidden = false;
        input.setAttribute("aria-invalid", "true");
        input.focus();
      }
    };
    input.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter") {
        e.preventDefault();
        // An unchanged name closes the box at once: the keyboard goes back to the sheet, as after a rename.
        if (input.value === before) (close(), toGrid());
        else commit();
      } else if (e.key === "Escape") {
        e.preventDefault();
        close();
        toGrid();
      }
    });
    input.addEventListener("blur", () => !done && (err.hidden ? commit() : close()));
  }
  // The tab under the pointer, not e.target: when the strip re-renders between the two clicks the event is
  // retargeted to the strip itself (Firefox), and the rename would silently not open.
  strip.addEventListener("dblclick", (e) =>
    rename((e.target.closest && e.target.closest("[role=tab]")) || tabs().find((t) => {
      const r = t.getBoundingClientRect();
      return e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
    })),
  );

  // ---- drag to reorder (pointer-driven so it behaves the same in every engine) ----
  let d = null;
  const clear = () => tabs().forEach((t) => (delete t.dataset.ins, delete t.dataset.drag));
  const slotAt = (x) => {
    const l = tabs();
    for (let i = 0; i < l.length; i++) {
      const r = l[i].getBoundingClientRect();
      if (x < r.left + r.width / 2) return i;
    }
    return l.length;
  };
  strip.addEventListener("pointerdown", (e) => {
    const t = e.target.closest && e.target.closest("[role=tab]");
    if (e.button !== 0 || e.pointerType === "touch" || !t || !writable()) return;
    d = { t, from: tabs().indexOf(t), x: e.clientX, y: e.clientY, on: false, slot: -1, id: e.pointerId };
  });
  strip.addEventListener("pointermove", (e) => {
    if (!d) return;
    if (!(e.buttons & 1)) return (d = null), clear();
    if (!d.on) {
      if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < SLOP) return;
      d.on = true;
      try {
        strip.setPointerCapture(d.id);
      } catch {
        /* capture is optional */
      }
    }
    d.slot = slotAt(e.clientX);
    clear();
    d.t.dataset.drag = "1";
    const l = tabs();
    if (d.slot < l.length) l[d.slot].dataset.ins = "before";
    else if (l.length) l[l.length - 1].dataset.ins = "after";
  });
  const end = (e) => {
    const g = d;
    d = null;
    clear();
    if (!g || !g.on) return;
    const eat = (c) => (c.stopPropagation(), c.preventDefault());
    strip.addEventListener("click", eat, { capture: true, once: true });
    setTimeout(() => strip.removeEventListener("click", eat, true), 0);
    if (e.type === "pointercancel" || g.slot < 0) return;
    // Tab buttons carry workbook sheet indexes (hidden sheets leave gaps), so map slots to those.
    const idx = tabs().map((t) => Number(t.dataset.g));
    const slot = g.slot > g.from ? g.slot - 1 : g.slot;
    if (slot === g.from) return;
    if (e.ctrlKey || e.altKey) return void run({ op: "duplicateSheet", index: idx[g.from], at: idx[Math.min(slot, idx.length - 1)] }).catch(fail);
    run({ op: "moveSheet", from: idx[g.from], to: idx[slot] }).catch(fail);
  };
  strip.addEventListener("pointerup", end);
  strip.addEventListener("pointercancel", end);

  // ---- right-click menu ----
  let menu = null;
  const closeMenu = () => {
    if (!menu) return;
    menu.remove();
    menu = null;
  };
  /** The keys of the tab bar's menus: arrows, letters, and Esc, which hands the keyboard to `back` (the sheet, by default). */
  const menuKeys = (m, back = toGrid) =>
    m.addEventListener("keydown", (e) => {
      const bs = [...m.querySelectorAll("button:not(:disabled)")];
      const i = bs.indexOf(e.target);
      if (e.key === "ArrowDown") bs[(i + 1) % bs.length].focus();
      else if (e.key === "ArrowUp") bs[(i - 1 + bs.length) % bs.length].focus();
      else if (e.key === "Escape") (closeMenu(), back());
      else if (!letterKey(e, bs, e.target)) return;
      e.preventDefault();
      e.stopPropagation();
    });
  strip.addEventListener("contextmenu", (e) => {
    if (!writable() || o.el.getAttribute("contextmenu") === "browser") return;
    e.preventDefault();
    const tab = e.target.closest("[role=tab]");
    openMenu(e.clientX, e.clientY, tab, e.button !== 2); // Shift+F10 and the Menu key raise it with no right button
  });
  function openMenu(x, y, tab, byKey) {
    closeMenu();
    // Reached with the keyboard on the tab: Esc goes back to the tab. From the sheet or with the mouse, to the sheet.
    const onTab = byKey && !!tab && tab === focused(root);
    const index = tab ? Number(tab.dataset.g) : 0;
    const only = tabs().length < 2;
    const items = [
      ["Insert", () => run({ op: "addSheet", at: index })],
      ["Delete", () => confirmDelete(tab, index), only],
      ["Rename", () => rename(tab)],
      ["Move or Copy…", () => moveCopy(tab, index)],
      ["Duplicate", () => run({ op: "duplicateSheet", index })],
      ["Tab Color", () => colors(tab, index)],
      ["Hide", () => run({ op: "setSheetState", index, state: "hidden" }), only],
      ["Unhide…", () => unhide(), !hiddenSheets().length],
    ];
    menu = document.createElement("div");
    menu.className = "shm";
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", "Sheet");
    for (const [label, fn, off] of items) {
      const b = document.createElement("button");
      b.type = "button";
      b.setAttribute("role", "menuitem");
      b.textContent = label;
      b.disabled = !!off;
      b.addEventListener("click", () => {
        closeMenu();
        toGrid(); // a box or dialog the row opens takes the keyboard next
        Promise.resolve(fn()).catch(fail);
      });
      menu.append(b);
    }
    const rb = root.getBoundingClientRect();
    menu.style.setProperty("left", Math.min(x - rb.left, rb.width - 170) + "px");
    menu.style.setProperty("bottom", rb.bottom - bar.getBoundingClientRect().top + "px");
    root.append(menu);
    menu.querySelector("button:not(:disabled)")?.focus();
    menuKeys(menu, () => (onTab && tab.isConnected ? tab.focus() : toGrid()));
  }
  // Move or Copy: pick the sheet to go before (or the end); "Create a copy" duplicates instead of moving.
  function moveCopy(tab, index) {
    const dlg = document.createElement("div");
    dlg.className = "shc shc-mc";
    dlg.setAttribute("role", "dialog");
    dlg.setAttribute("aria-label", "Move or Copy");
    const msg = document.createElement("p");
    msg.textContent = `Move or copy “${tab ? tab.textContent : "sheet"}” before:`;
    const sel = document.createElement("select");
    sel.setAttribute("aria-label", "Before sheet");
    for (const t of tabs()) sel.add(new Option(t.textContent, t.dataset.g));
    const total = tabs().length + hiddenSheets().length;
    sel.add(new Option("(move to end)", String(total)));
    const lab = document.createElement("label");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    lab.append(cb, " Create a copy");
    const ok = document.createElement("button");
    ok.type = "button";
    ok.textContent = "OK";
    const no = document.createElement("button");
    no.type = "button";
    no.textContent = "Cancel";
    const close = () => (dlg.remove(), toGrid());
    ok.addEventListener("click", () => {
      const before = Number(sel.value);
      close();
      const job = cb.checked
        ? run({ op: "duplicateSheet", index, at: before })
        : run({ op: "moveSheet", from: index, to: before > index ? before - 1 : before });
      job.catch(fail);
    });
    no.addEventListener("click", close);
    dlg.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") (e.preventDefault(), close());
    });
    dlg.append(msg, sel, lab, ok, no);
    root.append(dlg);
    sel.focus();
  }
  // A small in-frame confirm (not window.confirm): Delete is destructive, though one Undo brings it back.
  function confirmDelete(tab, index) {
    const name = tab ? tab.textContent : "this sheet";
    const dlg = document.createElement("div");
    dlg.className = "shc";
    dlg.setAttribute("role", "alertdialog");
    dlg.setAttribute("aria-label", "Delete sheet");
    const msg = document.createElement("p");
    msg.textContent = `Delete “${name}”? Its data is removed from the workbook. You can undo this.`;
    const ok = document.createElement("button");
    ok.type = "button";
    ok.className = "shc-ok";
    ok.textContent = "Delete";
    const no = document.createElement("button");
    no.type = "button";
    no.textContent = "Cancel";
    const close = () => (dlg.remove(), toGrid());
    ok.addEventListener("click", () => (close(), run({ op: "deleteSheet", index }).catch(fail)));
    no.addEventListener("click", close);
    dlg.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") (e.preventDefault(), close());
      else if (e.key === "Tab") (e.preventDefault(), (focused(root) === ok ? no : ok).focus());
    });
    dlg.append(msg, ok, no);
    root.append(dlg);
    no.focus();
  }
  function colors(tab, index) {
    closeMenu();
    menu = document.createElement("div");
    menu.className = "shm shm-c";
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", "Tab Color");
    const pick = (c) => {
      closeMenu();
      toGrid();
      run({ op: "setTabColor", index, color: c }).catch(fail);
    };
    for (const c of COLORS) {
      const b = document.createElement("button");
      b.type = "button";
      b.setAttribute("role", "menuitem");
      b.setAttribute("aria-label", c);
      b.className = "sw";
      b.style.setProperty("background", c);
      b.addEventListener("click", () => pick(c));
      menu.append(b);
    }
    const none = document.createElement("button");
    none.type = "button";
    none.setAttribute("role", "menuitem");
    none.textContent = "No Color";
    none.addEventListener("click", () => pick(null));
    menu.append(none);
    const rb = root.getBoundingClientRect();
    const tr = (tab || strip).getBoundingClientRect();
    menu.style.setProperty("left", Math.max(0, tr.left - rb.left) + "px");
    menu.style.setProperty("bottom", rb.bottom - bar.getBoundingClientRect().top + "px");
    root.append(menu);
    menu.querySelector("button")?.focus();
    menuKeys(menu);
  }
  // Hidden sheets are not tabs: the chrome lists them as `[data-hid]` for this menu.
  const hiddenSheets = () => [...(chrome()?.querySelectorAll(".t [data-hid]") || [])].map((n) => ({ index: Number(n.dataset.hid), name: n.textContent }));
  function unhide() {
    closeMenu();
    menu = document.createElement("div");
    menu.className = "shm";
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", "Unhide");
    for (const s of hiddenSheets()) {
      const b = document.createElement("button");
      b.type = "button";
      b.setAttribute("role", "menuitem");
      b.textContent = s.name;
      b.addEventListener("click", () => (closeMenu(), toGrid(), run({ op: "setSheetState", index: s.index, state: "visible" }).catch(fail)));
      menu.append(b);
    }
    const rb = root.getBoundingClientRect();
    menu.style.setProperty("left", "12px");
    menu.style.setProperty("bottom", rb.bottom - bar.getBoundingClientRect().top + "px");
    root.append(menu);
    menu.querySelector("button")?.focus();
    menuKeys(menu);
  }
  document.addEventListener("pointerdown", (e) => menu && !e.composedPath().includes(menu) && closeMenu(), { capture: true, signal });

  // Home > Cells > Format > Organize Sheets: the same rename box, Move or Copy dialog, colour menu and Unhide list as the tab
  // bar's right-click menu, opened on the active sheet.
  const onActive = async (open) => {
    if (!writable()) throw new Error("This document is open read-only.");
    await settled();
    const tab = strip.querySelector("[aria-current=true]");
    if (!tab) throw new Error("There is no active sheet.");
    open(tab, Number(tab.dataset.g));
  };
  return {
    rename: () => onActive((tab) => rename(tab)),
    moveCopy: () => onActive(moveCopy),
    tabColor: () => onActive(colors),
    unhide: async () => {
      if (!writable()) throw new Error("This document is open read-only.");
      if (!hiddenSheets().length) throw new Error("There are no hidden sheets to unhide.");
      unhide();
    },
  };
}
