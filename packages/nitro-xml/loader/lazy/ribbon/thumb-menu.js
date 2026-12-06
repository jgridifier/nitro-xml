// SPDX-License-Identifier: MIT
// Right-click / Shift+F10 / Menu-key menu on a slide thumbnail (#557): New Slide, Duplicate Slide, Delete Slide.
// The thumbnail under the pointer becomes the current slide first (the commands act on the current slide); every
// row sends the same `cmd` id as its ribbon button and is disabled when the chrome control for that id is.
import { openMenu, menuOpen } from "../ctxmenu.js";

/**
 * @param {{ pl: HTMLElement, root: HTMLElement, act: (op: string, arg?: string) => Promise<any>,
 *   ch: () => Element|null, fallback: () => void, onError: (e: unknown) => void }} o
 */
export function attachThumbMenu(o) {
  const control = (id) => {
    const c = o.ch() && o.ch().querySelector(`[data-a="cmd"][data-g="${id}"]`);
    return !!c && !c.disabled && c.getAttribute("aria-disabled") !== "true";
  };
  const items = () => {
    const row = (label, id, extra = true) => ({ label, id, disabled: !(control(id) && extra), run: () => o.act("cmd", id) });
    return [row("New Slide", "insert.slide"), row("Duplicate Slide", "insert.duplicate-slide"), row("Delete Slide", "home.delete-slide", o.pl.children.length > 1)];
  };
  const open = (x, y) => openMenu({ root: o.root, x, y, label: "Slide", items: items(), fallback: o.fallback, onError: o.onError });
  async function openFor(b, x, y) {
    if (b.getAttribute("aria-current") !== "true") await o.act("sheet", b.dataset.g);
    open(x, y);
  }
  o.pl.addEventListener("contextmenu", (e) => {
    const b = e.target.closest && e.target.closest("button[data-g]");
    if (!b || e.defaultPrevented) return;
    e.preventDefault();
    if (e.button === 2) openFor(b, e.clientX, e.clientY).catch(o.onError);
    else if (!menuOpen(o.root)) {
      const r = b.getBoundingClientRect();
      openFor(b, r.left + 8, r.bottom).catch(o.onError);
    }
  });
  o.pl.addEventListener(
    "keydown",
    (e) => {
      const b = e.target.closest && e.target.closest("button[data-g]");
      if (!b || !(e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) || e.ctrlKey || e.altKey || e.metaKey) return;
      e.preventDefault();
      e.stopPropagation();
      const r = b.getBoundingClientRect();
      openFor(b, r.left + 8, r.bottom).catch(o.onError);
    },
    true,
  );
}
