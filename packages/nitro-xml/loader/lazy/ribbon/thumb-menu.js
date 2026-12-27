// SPDX-License-Identifier: MIT
// Right-click / Shift+F10 / Menu-key menu on a slide thumbnail (#557): New Slide, Duplicate Slide, Delete Slide, each with its
// shortcut, then Layout (a submenu of the deck's layouts, the slide's own checked) and Hide Slide (a toggle, checked while the
// slide is hidden), with Add Section (and Rename Section, for a slide in a section) after Layout (#1433). Cut, Copy and Paste come first, as in PowerPoint: they use the engine's slide clipboard (#1422), and Paste is
// disabled until a slide was copied or cut.
// The thumbnail under the pointer becomes the current slide first (the commands act on the current slide); every
// row sends the same `cmd` id as its ribbon button and is disabled when the chrome control for that id is.
import { openMenu, menuOpen } from "../ctxmenu.js";
import { cmdReader } from "../cmd-state.js";

/**
 * @param {{ pl: HTMLElement, root: HTMLElement, menuRoot?: ParentNode, act: (op: string, arg?: string) => Promise<any>,
 *   ch: () => Element|null, fallback: () => void, onError: (e: unknown) => void }} o
 */
export function attachThumbMenu(o) {
  const control = (id) => {
    const c = o.ch() && o.ch().querySelector(`[data-a="cmd"][data-g="${id}"]`);
    return !!c && !c.disabled && c.getAttribute("aria-disabled") !== "true";
  };
  const items = () => {
    const row = (label, id, shortcut, extra = true) => ({ label, id, shortcut, disabled: !(control(id) && extra), run: () => o.act("cmd", id) });
    // The deck's layouts and the current slide's own come from the strip, as the Layout gallery reads them.
    const strip = o.ch() && o.ch().querySelector("[data-playouts]");
    let names = [];
    try {
      names = strip && strip.dataset.playouts ? JSON.parse(strip.dataset.playouts) : [];
    } catch (e) {
      o.onError(e);
    }
    const current = strip && strip.dataset.player !== "" && strip.dataset.player != null ? Number(strip.dataset.player) : -1;
    const layout = {
      label: "Layout",
      disabled: !(control("home.layout") && names.length),
      sub: names.map((name, i) => ({ label: name, checked: i === current, run: () => o.act("cmd", `home.layout=${i}`) })),
    };
    const hide = cmdReader(o.ch())("home.hide-slide");
    // Add Section and Rename Section (#1433) ask for the name in the same small dialog as the ribbon's Section menu.
    const ask = (label, id, kind) => ({
      label,
      id,
      disabled: !control(id),
      run: () => import("./spacing-dialog.js").then((d) => d.openSpacingDialog(o.root, (cmd) => o.act("cmd", cmd), o.pl.querySelector("[aria-current=true]"), kind, o.ch())),
    });
    return [
      row("Cut", "home.cut-slide", "Ctrl+X", o.pl.children.length > 1),
      row("Copy", "home.copy-slide", "Ctrl+C"),
      row("Paste", "home.paste-slides", "Ctrl+V"),
      "-",
      row("New Slide", "insert.slide", "Ctrl+M"),
      row("Duplicate Slide", "insert.duplicate-slide", "Ctrl+D"),
      row("Delete Slide", "home.delete-slide", "Del", o.pl.children.length > 1),
      "-",
      layout,
      ask("Add Section", "home.section-add", "section-add"),
      // Rename Section is offered only for a slide in a section (a deck with none has nothing to rename).
      ...(control("home.section-rename") ? [ask("Rename Section", "home.section-rename", "section")] : []),
      "-",
      { label: "Hide Slide", id: "home.hide-slide", checked: hide.on, disabled: !hide.has || hide.dis, run: () => o.act("cmd", "home.hide-slide") },
    ];
  };
  // contextmenu="browser" on the element: the host keeps the browser's own menu (#557).
  const browserMenu = () => !!o.root.host && o.root.host.getAttribute("contextmenu") === "browser";
  const open = (x, y) => openMenu({ root: o.menuRoot || o.root, x, y, label: "Slide", items: items(), fallback: o.fallback, onError: o.onError });
  async function openFor(b, x, y) {
    if (b.getAttribute("aria-current") !== "true") await o.act("sheet", b.dataset.g);
    open(x, y);
  }
  o.pl.addEventListener("contextmenu", (e) => {
    const b = e.target.closest && e.target.closest("button[data-g]");
    if (!b || e.defaultPrevented || browserMenu()) return;
    e.preventDefault();
    if (e.button === 2) openFor(b, e.clientX, e.clientY).catch(o.onError);
    else if (!menuOpen(o.menuRoot || o.root)) {
      const r = b.getBoundingClientRect();
      openFor(b, r.left + 8, r.bottom).catch(o.onError);
    }
  });
  o.pl.addEventListener(
    "keydown",
    (e) => {
      const b = e.target.closest && e.target.closest("button[data-g]");
      if (!b || !(e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) || e.ctrlKey || e.altKey || e.metaKey || browserMenu()) return;
      e.preventDefault();
      e.stopPropagation();
      const r = b.getBoundingClientRect();
      openFor(b, r.left + 8, r.bottom).catch(o.onError);
    },
    true,
  );
}
