// SPDX-License-Identifier: MIT
// Office-style context menu shell (#557), lazy: off the eager budget. It only draws a `role=menu`, moves focus
// with the arrow keys and hands the activated row back to its caller; which rows exist, whether they are enabled
// and which existing command each one runs is decided by the per-app files (xlsx-ctxmenu.js, pptx-ctxmenu.js,
// ribbon/thumb-menu.js). A letter runs or finds a row as in Office (menu-letters.js).
import { menuIcon } from "./menu-icons.js";
import { letterKey } from "./menu-letters.js";

const STYLE = `
.nx-cx{position:fixed;z-index:60;box-sizing:border-box;min-width:200px;max-width:min(320px,94vw);display:flex;flex-direction:column;padding:4px;background:var(--nx-surface-2,var(--bg,var(--nx-bg,#fff)));color:var(--fg,var(--nx-ink,#242424));border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r2,var(--nx-radius-lg,6px));box-shadow:var(--sh,var(--nx-elev-3,0 8px 24px rgba(0,0,0,.22)));animation:nx-in var(--d2,var(--nx-dur-2,150ms)) var(--ez-out,var(--nx-ease-out,cubic-bezier(.1,.9,.2,1)));font:var(--t-md,var(--nx-text-md,13px))/1.3 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif))}
.nx-cx:focus{outline:none}
.nx-cx [role^=menuitem]{all:unset;box-sizing:border-box;position:relative;padding:5px 12px;cursor:pointer;border-radius:var(--rs,var(--nx-radius-sm,2px));white-space:nowrap;transition:background-color var(--d1,var(--nx-dur-1,80ms)) linear}
.nx-cx [role^=menuitem]:hover:not([aria-disabled=true]),.nx-cx [role^=menuitem]:focus-visible{background:var(--hov,var(--nx-hover,color-mix(in srgb,currentcolor 8%,transparent)));outline:none}
.nx-cx [role^=menuitem][aria-disabled=true]{opacity:.45;cursor:default}
.nx-cx [role^=menuitem][data-k]{display:flex;align-items:center;justify-content:space-between;gap:24px}
.nx-cx [role^=menuitem][data-sub]{padding-right:28px}
.nx-cx [role^=menuitem][data-sub]::after{content:"";position:absolute;right:12px;top:50%;width:5px;height:5px;margin-top:-3px;border:solid var(--mut,var(--nx-ink-muted,#605e5c));border-width:1px 1px 0 0;rotate:45deg}
/* icons share one column with the tick of a toggle, so every label of a menu starts at the same place */
.nx-cx[data-ic] [role^=menuitem]{padding-left:36px}
.nx-cx svg.ci{position:absolute;left:10px;top:50%;width:16px;height:16px;margin-top:-8px;fill:none;stroke:var(--nx-icon,currentColor);stroke-width:var(--nx-icon-stroke,1.25);stroke-linecap:round;stroke-linejoin:round;pointer-events:none}
.nx-cx svg.ci *{vector-effect:non-scaling-stroke}
.nx-cx svg.ci .a{stroke:var(--nx-icon-accent,var(--acc,var(--nx-accent,currentColor)))}
.nx-cx [role^=menuitem][data-k]::after{content:attr(data-k) / "";color:var(--mut,var(--nx-ink-muted,#605e5c));font-size:12px}
.nx-cx [role=menuitemcheckbox]::before{content:"";position:absolute;left:1px;width:10px;font-size:11px;text-align:center}
.nx-cx [role=menuitemcheckbox][aria-checked=true]::before{content:"\\2713" / "";font-weight:600}
.nx-cx[data-ic] [role=menuitemcheckbox]::before{left:13px}
.nx-cx [aria-checked=true] svg.ci{display:none}
.nx-cx [role=separator]{height:1px;margin:4px 2px;background:var(--bd,var(--nx-border,#e1dfdd))}
@keyframes nx-in{from{opacity:0;transform:translateY(-4px)}}
@media(prefers-reduced-motion:reduce){.nx-cx{animation-duration:.01ms}.nx-cx [role^=menuitem]{transition-duration:.01ms}}
`;

/** The element that has focus now, looking through open shadow roots. */
const deepActive = () => {
  let a = document.activeElement;
  while (a && a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
  return a;
};

/**
 * Open a context menu inside `root` (a shadow root or an element) and focus its first enabled row.
 * `items`: `{ label, run, disabled?, reason?, id?, shortcut?, sub?, checked?, stay? }` rows (`reason` is the tooltip of a disabled row; `sub` is a list of rows opening a submenu; `checked` makes the row a checkbox; `stay` on a checkbox row leaves the menu open after it is ticked) and `"-"` separators; `area` names the menu for host rows (cell, row, col, shape, slide). Choosing an enabled row closes the menu,
 * returns focus to where it was (or `fallback()`) and runs `run`; a rejected `run` goes to `onError`.
 * Esc and Tab close and restore focus; a press outside, a resize and a window blur just close.
 * @returns {{ close: (restore?: boolean) => void }}
 */
export function openMenu({ root, x, y, label, items, fallback, onError, area }) {
  if (root._nxCx) root._nxCx.close(false);
  // Extension API: host rows (registerContextItem) whose predicate holds for this area, after the built-in ones.
  const host = area && root.host && root.host._ext && root.host._ext.ctx(area);
  if (host && host.length) items = [...items, "-", ...host];
  if (!root.querySelector("style[data-nx-cx]")) {
    const st = document.createElement("style");
    st.dataset.nxCx = "1";
    st.textContent = STYLE;
    root.appendChild(st);
  }
  const back = deepActive();
  let child = null; // the open submenu, if any
  const closeChild = () => {
    if (child) child.menu.remove();
    child = null;
    for (const r of menu.querySelectorAll("[aria-expanded=true]")) r.setAttribute("aria-expanded", "false");
  };
  const build = (list, name, isChild) => {
    const m = document.createElement("div");
    m.className = "nx-cx";
    m.setAttribute("part", "context-menu");
    m.setAttribute("role", "menu");
    m.setAttribute("aria-label", name);
    m.tabIndex = -1;
    for (const it of list) {
      if (it === "-") {
        const s = document.createElement("div");
        s.setAttribute("role", "separator");
        m.appendChild(s);
        continue;
      }
      const b = document.createElement("button");
      b.type = "button";
      // A row with `checked` (true or false) is a toggle: PowerPoint's Hide Slide stays checked while the slide is hidden.
      const toggle = typeof it.checked === "boolean";
      b.setAttribute("role", toggle ? "menuitemcheckbox" : "menuitem");
      if (toggle) b.setAttribute("aria-checked", String(it.checked));
      b.tabIndex = -1;
      b.textContent = it.label;
      // The icon is decoration: the row's text stays the label alone.
      const icon = menuIcon(it.id);
      if (icon) {
        b.prepend(icon);
        m.dataset.ic = "";
      }
      if (it.shortcut) {
        // Drawn by CSS (`::after`), so the row's text and accessible name stay the label; announced as a shortcut instead.
        b.dataset.k = it.shortcut;
        b.setAttribute("aria-keyshortcuts", it.shortcut);
      }
      if (it.id) b.dataset.id = it.id;
      if (it.disabled) b.setAttribute("aria-disabled", "true");
      // Excel's greyed rows say why in a tooltip.
      if (it.disabled && it.reason) b.title = it.reason;
      if (it.sub) {
        b.setAttribute("aria-haspopup", "menu");
        b.setAttribute("aria-expanded", "false");
        b.dataset.sub = "1";
      }
      b.addEventListener("click", () => {
        if (it.disabled) return;
        if (it.sub) return openSub(b, it, m);
        // A `stay` toggle (the status bar's Customize list) keeps the menu open: it flips its tick and runs, and the
        // menu closes on Escape or a press outside, as the Office list does.
        if (it.stay && toggle) {
          it.checked = !it.checked;
          b.setAttribute("aria-checked", String(it.checked));
          Promise.resolve()
            .then(it.run)
            .catch(onError);
          return;
        }
        close(true);
        Promise.resolve()
          .then(it.run)
          .catch(onError);
      });
      if (!isChild) b.addEventListener("pointerenter", () => (it.sub && !it.disabled ? openSub(b, it, m, true) : closeChild()));
      m.appendChild(b);
    }
    m.addEventListener("contextmenu", (e) => e.preventDefault());
    return m;
  };
  const rowsOf = (m) => [...m.querySelectorAll("[role^=menuitem]")];
  const place = (m, x, y) => {
    const w = m.offsetWidth;
    const h = m.offsetHeight;
    m.style.left = Math.max(4, Math.min(x, innerWidth - w - 4)) + "px";
    m.style.top = Math.max(4, Math.min(y, innerHeight - h - 4)) + "px";
  };
  function openSub(row, it, parent, hover) {
    if (child && child.row === row) return;
    closeChild();
    row.setAttribute("aria-expanded", "true");
    const m = build(it.sub, it.label, true);
    m.dataset.sub = "1";
    root.appendChild(m);
    const r = row.getBoundingClientRect();
    // Flip to the left when there is no room on the right.
    place(m, r.right + m.offsetWidth + 8 > innerWidth ? r.left - m.offsetWidth : r.right - 2, r.top - 4);
    m.addEventListener("keydown", (e) => {
      if (e.key === "Escape" || e.key === "ArrowLeft") {
        closeChild();
        row.focus({ preventScroll: true });
        e.stopPropagation();
        e.preventDefault();
      } else navKey(e, m);
    });
    child = { menu: m, row };
    if (!hover) (rowsOf(m).find((b) => b.getAttribute("aria-disabled") !== "true") || m).focus({ preventScroll: true });
  }
  const menu = build(items, label, false);
  const refocus = () => {
    if (back && back.isConnected && back !== document.body) back.focus({ preventScroll: true });
    else fallback && fallback();
  };
  const navKey = (e, m) => {
    const l = rowsOf(m);
    const at = l.indexOf(m.getRootNode().activeElement);
    let handled = true;
    if (e.key === "Escape") close(true);
    else if (e.key === "Tab") close(true);
    else if (e.key === "ArrowDown") l[(at + 1) % l.length].focus();
    else if (e.key === "ArrowUp") l[(at - 1 + l.length) % l.length].focus();
    else if (e.key === "Home") l[0].focus();
    else if (e.key === "End") l[l.length - 1].focus();
    else if (e.key === "ArrowRight" && l[at] && l[at].dataset.sub && l[at].getAttribute("aria-disabled") !== "true") l[at].click();
    else if (letterKey(e, l, l[at])) handled = true;
    else handled = e.key !== "Enter" && e.key !== " " && e.key !== "ArrowRight" && e.key !== "ArrowLeft";
    // Nothing typed into the menu may reach the document behind it (a letter would start a cell edit).
    e.stopPropagation();
    if (handled) e.preventDefault();
  };
  menu.addEventListener("keydown", (e) => navKey(e, menu));
  const away = (e) => {
    const p = e.composedPath();
    if (!p.includes(menu) && !(child && p.includes(child.menu))) close(false);
  };
  const dismiss = () => close(false);
  document.addEventListener("pointerdown", away, true);
  window.addEventListener("resize", dismiss);
  window.addEventListener("blur", dismiss);
  function close(restore) {
    if (!menu.isConnected) return;
    document.removeEventListener("pointerdown", away, true);
    window.removeEventListener("resize", dismiss);
    window.removeEventListener("blur", dismiss);
    closeChild();
    menu.remove();
    if (root._nxCx === handle) root._nxCx = null;
    if (restore) refocus();
  }
  root.appendChild(menu);
  place(menu, x, y);
  const first = rowsOf(menu).find((b) => b.getAttribute("aria-disabled") !== "true") || menu;
  first.focus({ preventScroll: true });
  const handle = { close, menu };
  root._nxCx = handle;
  return handle;
}

/** True while a menu opened in `root` is showing. */
export const menuOpen = (root) => !!(root._nxCx && root._nxCx.menu.isConnected);
