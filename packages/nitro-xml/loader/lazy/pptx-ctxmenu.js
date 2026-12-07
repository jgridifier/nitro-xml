// SPDX-License-Identifier: MIT
// PowerPoint right-click / Shift+F10 / Menu-key context menus on the slide (#557), lazy: off the eager budget.
// A shape menu (Cut, Copy, Paste, Bring to Front, Send to Back, Duplicate, Delete) and an empty-slide menu
// (Paste, Layout). Every row sends the same `cmd` id as its ribbon button and is disabled when the chrome control
// for that id is. A right-click on a shape that is not selected selects it first, as a left click would; on a
// selected shape it keeps the selection (several shapes stay selected). While text is edited the browser's own
// menu stays: Cut, Copy and Paste there act on the text.
import { openMenu, menuOpen } from "./ctxmenu.js";
import { markEdited } from "./ribbon/dirty.js";

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxPptxCtx) return;
  el._nxPptxCtx = 1;
  const editingText = () => !!(el._nxPptxEditing && el._nxPptxEditing());
  const inChrome = (e) => e.composedPath().some((n) => n.classList && n.classList.contains("chrome"));
  const refocus = () => (el._nxpTa || v).focus({ preventScroll: true });
  const fail = (err) => el._emitError(err);
  const selected = () => [...sr.querySelectorAll(".pptx-sel")];

  const control = (id) => el._ch && el._ch.querySelector(`[data-a="cmd"][data-g="${id}"]`);
  const cmd = (label, id) => {
    const c = control(id);
    return {
      label,
      id,
      disabled: !c || c.disabled || c.getAttribute("aria-disabled") === "true",
      run: async () => {
        el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
        await el.shellAction("cmd", id);
        el._tick();
        markEdited(el);
      },
    };
  };
  const items = (onShape) =>
    onShape
      ? [
          cmd("Cut", "home.cut"),
          cmd("Copy", "home.copy"),
          cmd("Paste", "home.paste"),
          "-",
          cmd("Bring to Front", "home.bring-to-front"),
          cmd("Send to Back", "home.send-to-back"),
          "-",
          cmd("Duplicate", "home.duplicate"),
          cmd("Delete", "home.delete"),
        ]
      : [cmd("Paste", "home.paste"), "-", cmd("Layout", "home.layout")];
  const open = (x, y) => {
    const onShape = selected().length > 0;
    openMenu({ root: sr, x, y, label: onShape ? "Shape" : "Slide", area: onShape ? "shape" : "slide", items: items(onShape), fallback: refocus, onError: fail });
  };

  /** Shift+F10 / Menu key: at the selected shape, else the top-left of the slide. */
  function openAtSelection() {
    const box = (selected()[0] || sr.querySelector("[aria-roledescription=slide]") || v).getBoundingClientRect();
    open(box.left + 8, box.top + 8);
  }

  /** Select what is under the pointer as a left click would, and wait until the engine has painted the result. */
  async function selectUnder(e) {
    const init = { bubbles: true, composed: true, clientX: e.clientX, clientY: e.clientY, button: 0, pointerId: 1, pointerType: "mouse", isPrimary: true };
    const target = e.composedPath()[0];
    target.dispatchEvent(new PointerEvent("pointerdown", { ...init, buttons: 1 }));
    target.dispatchEvent(new PointerEvent("pointerup", { ...init, button: 2, buttons: 0 }));
    el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
    await el._d.tick();
    // The shape menu acts on the shape: a right-click on its text leaves edit (the caret layer treats the press as a click).
    if (el._nxPptxEdit) el._nxPptxEdit(false);
  }

  el.addEventListener("contextmenu", (e) => {
    if (e.defaultPrevented || !e.composedPath().includes(v) || inChrome(e) || editingText() || !el.document) return;
    e.preventDefault();
    if (e.button !== 2) {
      if (!menuOpen(sr)) openAtSelection();
      return;
    }
    const keep = e.composedPath().some((n) => n.classList && n.classList.contains("pptx-sel"));
    const { clientX: x, clientY: y } = e;
    (keep ? Promise.resolve() : selectUnder(e)).then(() => open(x, y)).catch(fail);
  });
  el.addEventListener(
    "keydown",
    (e) => {
      const key = e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey);
      if (!key || e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented || inChrome(e) || editingText() || !el.document) return;
      if (e.composedPath().some((n) => n.getAttribute && n.getAttribute("role") === "menu")) return;
      e.preventDefault();
      e.stopPropagation();
      openAtSelection();
    },
    true,
  );
}
