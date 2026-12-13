// SPDX-License-Identifier: MIT
// The Undo and Redo lists (#1262, #1285): the arrow beside Undo and Redo in the Quick Access Toolbar opens the steps the
// engine can take, newest first, each named in the app's words (the engine owns the names: `host-undo-history`). Resting on
// a step (or arrowing to it) marks it and every newer step, and the footer says how many: "Undo 3 Actions". Choosing one
// takes all of them as one operation (`edit.undo-n:3`), so the document repaints once and Redo gets the steps in order.
// Loaded by the ribbon on the first press of an arrow (Alt+Down on the button works too), so none of it is in the
// first-load budget.
//
// Keys: Up / Down move the mark, Home / End jump, Enter or Space applies, Esc closes and gives focus back to the document.

import { hostRead } from "../s.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");
const EDGE = 4;

/** "Undo 1 Action" / "Undo 3 Actions": the footer for a mark that covers `n` steps. */
export const footerText = (verb, n) => `${verb} ${n} ${n === 1 ? "Action" : "Actions"}`;

/**
 * @param {{ root: HTMLElement, el: any, run: (id: string) => Promise<unknown>, refocus: () => void,
 *   fail: (e: unknown) => void, sync: () => void }} o
 */
export function attachUndoList(o) {
  const menu = document.createElement("div");
  // `dm` keeps presses and keys in it away from the ribbon's own menu handling; `uhm` is this menu.
  menu.className = "dm uhm";
  menu.setAttribute("role", "menu");
  menu.hidden = true;
  o.root.append(menu);
  let opener = null;
  let kind = "undo";
  let count = 0;
  let marked = -1;
  let pending = null;

  const verb = () => (kind === "redo" ? "Redo" : "Undo");
  const buttons = () => [...menu.querySelectorAll("button[data-i]")];
  const foot = () => menu.querySelector(".uhf");

  /** Mark steps 0..i (the newest i + 1), or none for -1. */
  function mark(i) {
    marked = i;
    buttons().forEach((b, n) => (n <= i ? b.setAttribute("data-on", "") : b.removeAttribute("data-on")));
    foot().textContent = i < 0 ? "Cancel" : footerText(verb(), i + 1);
  }

  function place(btn) {
    const r = (btn.closest(".qat") || btn).getBoundingClientRect();
    const b = o.root.getBoundingClientRect();
    menu.style.left = "0";
    menu.style.top = "0";
    menu.hidden = false;
    const m = menu.getBoundingClientRect();
    let x = btn.getBoundingClientRect().left;
    if (x + m.width > innerWidth - EDGE) x = Math.max(EDGE, innerWidth - EDGE - m.width);
    menu.style.left = x - b.left + "px";
    menu.style.top = r.bottom - b.top + "px";
  }

  function close(focusDoc) {
    pending = null;
    if (!opener) return;
    const b = opener;
    opener = null;
    menu.hidden = true;
    b.setAttribute("aria-expanded", "false");
    if (focusDoc) o.refocus();
  }

  async function open(btn, it) {
    if (opener === btn) return close(true);
    close(false);
    kind = it.uh;
    const mine = (pending = Symbol());
    const lists = await hostRead(o.el, "host-undo-history", "");
    if (pending !== mine) return;
    pending = null;
    const list = lists[kind];
    // An empty list has nothing to offer: the arrow is disabled with the button, this only guards a stale press.
    if (!Array.isArray(list) || !list.length) return;
    opener = btn;
    count = list.length;
    btn.setAttribute("aria-expanded", "true");
    menu.setAttribute("aria-label", `${verb()} list`);
    menu.dataset.testid = `${kind}-list`;
    menu.innerHTML =
      list.map((e, i) => `<button type="button" role="menuitem" tabindex="-1" data-i="${i}" data-testid="${kind}-list-item" title="${esc(e.label)}"><span>${esc(e.label)}</span></button>`).join("") +
      `<div class="uhf" role="status" data-testid="${kind}-list-footer"></div>`;
    place(btn);
    mark(0);
    buttons()[0].focus();
  }

  /** Take the marked steps and the ones newer than it as one operation; the document has focus again. */
  function apply(i) {
    const n = i + 1;
    const k = kind;
    close(false);
    Promise.resolve(o.run(`edit.${k}-n:${n}`)).then(
      () => o.sync(),
      async (e) => {
        // A run that stopped part way has already changed the document and the lists: show where it stands, then report.
        try {
          await o.el.shellAction("ui", "");
        } catch (again) {
          o.fail(again);
        }
        o.sync();
        o.fail(e);
      },
    );
    o.refocus();
  }

  menu.addEventListener("click", (e) => {
    const t = e.target.closest("button[data-i]");
    if (!t || t.disabled) return;
    // The ribbon's own menu handling must not also act on a press in this menu.
    e.stopPropagation();
    apply(Number(t.dataset.i));
  });
  menu.addEventListener("pointerover", (e) => {
    const t = e.target.closest("button[data-i]");
    if (t) mark(Number(t.dataset.i));
  });
  menu.addEventListener("pointerleave", () => mark(-1));
  menu.addEventListener("focusin", (e) => {
    const t = e.target.closest("button[data-i]");
    if (t) mark(Number(t.dataset.i));
  });
  menu.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      return close(true);
    }
    if (e.key === "Tab") return close(false);
    const at = Math.max(0, marked);
    const go = (i) => buttons()[(i + count) % count].focus();
    if (e.key === "ArrowDown") go(at + 1);
    else if (e.key === "ArrowUp") go(at - 1);
    else if (e.key === "Home") go(0);
    else if (e.key === "End") go(count - 1);
    else if (e.key === "Enter" || e.key === " ") apply(at);
    else return;
    e.preventDefault();
  });

  const onPointer = (e) => opener && !e.composedPath().some((n) => n === menu || n === opener) && close(false);
  document.addEventListener("pointerdown", onPointer);

  return {
    /** A press on an arrow (`it.uh` is `undo` or `redo`): open its list, or close it again. */
    press: (btn, it) => open(btn, it),
    close: () => close(false),
    destroy() {
      document.removeEventListener("pointerdown", onPointer);
      menu.remove();
    },
  };
}
