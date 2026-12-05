// SPDX-License-Identifier: MIT
// Right-click / Shift+F10 / Menu-key context menus for the Office-style frame (#557).
// Every item sends the same `cmd` id as its ribbon button (act("cmd", id)); enabled state mirrors the
// Rust chrome control for that id, so a menu row can never drift from the ribbon.
import { officeCommandHidden } from "./commands.js";

const SEP = "-";
const c = (id, label) => ({ id, label });
const EDIT = [c("home.cut", "Cut"), c("home.copy", "Copy"), c("home.paste", "Paste")];

/** Menu rows per app; `-` is a separator. */
export const MENUS = {
  xlsx: [
    ...EDIT,
    c("home.paste-values", "Paste Values"),
    SEP,
    c("cells.insert-rows", "Insert Rows"),
    c("cells.insert-columns", "Insert Columns"),
    c("cells.delete-rows", "Delete Rows"),
    c("cells.delete-columns", "Delete Columns"),
    c("home.clear-contents", "Clear Contents"),
    SEP,
    c("data.sort-asc", "Sort A to Z"),
    c("data.sort-desc", "Sort Z to A"),
    c("data.filter", "Filter"),
    SEP,
    c("format.cells", "Format Cells…"),
    c("format.row-height", "Row Height…"),
    c("format.column-width", "Column Width…"),
    c("format.hide-rows", "Hide Rows"),
    c("format.unhide-rows", "Unhide Rows"),
    c("format.hide-columns", "Hide Columns"),
    c("format.unhide-columns", "Unhide Columns"),
  ],
  docx: [
    ...EDIT,
    SEP,
    c("home.font-settings", "Font…"),
    c("home.bullets", "Bullets"),
    c("home.numbering", "Numbering"),
    c("insert.link", "Link…"),
    c("insert.table", "Insert Table"),
  ],
  pptx: [
    ...EDIT,
    c("home.duplicate", "Duplicate"),
    c("home.delete", "Delete"),
    SEP,
    c("home.bring-to-front", "Bring to Front"),
    c("home.send-to-back", "Send to Back"),
    SEP,
    c("insert.slide", "New Slide"),
    c("insert.duplicate-slide", "Duplicate Slide"),
    c("home.delete-slide", "Delete Slide"),
  ],
};

/** True when the host asked for the browser's own menu (`contextmenu="browser"` or `.contextMenu = "browser"`). */
export const wantsBrowserMenu = (el) => el.getAttribute?.("contextmenu") === "browser" || el.contextMenu === "browser";

/**
 * @param {{ root: HTMLElement, stage: HTMLElement, el: HTMLElement, format: string,
 *   act: (op: string, arg?: string) => any, ch: () => Element|null, after: () => void }} o
 * @returns {() => void} dispose
 */
export function mountContextMenu(o) {
  const menu = document.createElement("div");
  menu.className = "cx";
  menu.setAttribute("role", "menu");
  menu.setAttribute("aria-label", "Context menu");
  menu.hidden = true;
  o.root.appendChild(menu);
  let restore = null;

  const rows = () => [...menu.querySelectorAll("[role=menuitem]:not([disabled])")];
  function close(focus) {
    if (menu.hidden) return;
    menu.hidden = true;
    menu.replaceChildren();
    focus && restore && restore.focus && restore.focus();
    restore = null;
  }
  function items() {
    const chrome = o.ch();
    const out = [];
    for (const m of MENUS[o.format]) {
      if (m === SEP) {
        out.length && out[out.length - 1] !== SEP && out.push(SEP);
        continue;
      }
      const ctl = chrome && chrome.querySelector(`[data-a="cmd"][data-g="${m.id}"]`);
      if (officeCommandHidden(o.format, !!chrome, !!ctl)) continue;
      out.push({ ...m, disabled: !chrome || (ctl ? ctl.disabled : false) });
    }
    while (out[out.length - 1] === SEP) out.pop();
    return out;
  }
  function open(x, y) {
    restore = document.activeElement;
    const esc = (s) => s.replace(/[&<>"]/g, (ch) => "&#" + ch.charCodeAt(0) + ";");
    menu.innerHTML = items()
      .map((m) =>
        m === SEP
          ? `<div role="separator"></div>`
          : `<button type="button" role="menuitem" tabindex="-1" data-testid="ctx-${m.id}" data-id="${m.id}"${m.disabled ? ' disabled aria-disabled="true"' : ""}>${esc(m.label)}</button>`,
      )
      .join("");
    const b = o.root.getBoundingClientRect();
    menu.hidden = false;
    const w = menu.offsetWidth;
    const h = menu.offsetHeight;
    menu.style.left = Math.max(8, Math.min(x, innerWidth - w - 8)) - b.left + "px";
    menu.style.top = Math.max(8, Math.min(y, innerHeight - h - 8)) - b.top + "px";
    const first = rows()[0];
    first ? first.focus() : menu.focus();
  }

  /** Office moves the selection to the target first. Xlsx keeps an existing multi-cell range. */
  function select(ev) {
    const target = o.el._v || o.el;
    if (o.format === "xlsx") {
      const ref = (o.ch()?.querySelector(".xfb-name")?.textContent || "").trim();
      if (/^[A-Z]+\d+:[A-Z]+\d+$/.test(ref)) return;
    }
    const init = { bubbles: true, composed: true, clientX: ev.clientX, clientY: ev.clientY, button: 0, pointerId: 1, pointerType: "mouse" };
    target.dispatchEvent(new PointerEvent("pointerdown", { ...init, buttons: 1 }));
    target.dispatchEvent(new PointerEvent("pointerup", { ...init, buttons: 0 }));
  }

  const onCtx = (ev) => {
    if (wantsBrowserMenu(o.el) || !o.ch()) return;
    ev.preventDefault();
    if (ev.clientX || ev.clientY) select(ev);
    // Keyboard (Shift+F10 / Menu key) reports 0,0: anchor at the stage's top-left corner.
    const r = o.stage.getBoundingClientRect();
    const x = ev.clientX || r.left + 24;
    const y = ev.clientY || r.top + 24;
    // Let the synthetic click settle in the engine so the enabled state reflects the new selection.
    setTimeout(() => open(x, y), 60);
  };
  o.stage.addEventListener("contextmenu", onCtx);
  const onClick = (ev) => {
    const b = ev.target.closest("[role=menuitem]");
    if (!b || b.disabled) return;
    const id = b.dataset.id;
    close(true);
    o.act("cmd", id);
    o.after();
  };
  menu.addEventListener("click", onClick);
  menu.addEventListener("keydown", (ev) => {
    const l = rows();
    const i = l.indexOf(document.activeElement);
    if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      close(true);
    } else if (ev.key === "Tab") close(false);
    else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(ev.key)) {
      ev.preventDefault();
      if (l.length) l[ev.key === "Home" ? 0 : ev.key === "End" ? l.length - 1 : (i + (ev.key === "ArrowDown" ? 1 : -1) + l.length) % l.length].focus();
    }
  });
  const away = (ev) => !menu.hidden && !ev.composedPath().includes(menu) && close(false);
  document.addEventListener("pointerdown", away);
  return () => {
    o.stage.removeEventListener("contextmenu", onCtx);
    document.removeEventListener("pointerdown", away);
    menu.remove();
  };
}
