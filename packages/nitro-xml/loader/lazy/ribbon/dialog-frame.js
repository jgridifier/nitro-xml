// SPDX-License-Identifier: MIT
// What every dialog of the editor shares, whichever file draws it: its title bar moves it, as in Office, and carries
// a close mark; its boxes and lists follow the theme (a browser draws them white in a dark one). One listener on the frame
// serves them all, the ones inside the viewer's shadow root too, so a new dialog needs nothing but an `h2` in its box.

/** The box of each dialog family: ribbon/*-dialog.js, xlsx-cell-shift.js, xlsx-dialog-kit.js, docx-word-count.js. */
const BOX = ".cfd-b,.nx-cs-dlg,.xg-rd,.wcd";
const MARK = 40; // px at the title's end that close the dialog

const H2 = ":is(.cfd-b,.nx-cs-dlg,.xg-rd,.wcd)>h2";
const IN = ":is(.cfd,.nx-cs-dlg,.xg-rd)";
const BG = "var(--bg,var(--nx-bg,#fff))";
const LINE = "1px solid var(--bds,var(--nx-border-strong,#8a8886))";
const ACC = "var(--acc,var(--nx-accent,#185abd))";
const SEL = `var(--sel,var(--nx-sel,color-mix(in srgb,${ACC} 14%,${BG})))`;
const STROKE = (deg) => `linear-gradient(${deg}deg,transparent calc(50% - .6px),currentColor calc(50% - .6px) calc(50% + .6px),transparent calc(50% + .6px))`;

/** Goes into the frame's sheet and into the viewer's shadow root. */
export const DIALOG_CSS = `
.cfd,.wcd,.nx-cs-dlg,.xg-rd{color-scheme:var(--nx-scheme,light);accent-color:${ACC}}
${H2}{position:relative;padding-right:${MARK}px;cursor:default;user-select:none;-webkit-user-select:none;touch-action:none}
${H2}::after{content:"";position:absolute;right:-6px;top:50%;width:28px;height:28px;margin-top:-14px;border-radius:var(--r,var(--nx-radius,4px));background:${STROKE(45)} center/11px 11px no-repeat,${STROKE(-45)} center/11px 11px no-repeat;opacity:.75}
.nx-cs-dlg>h2::after{right:4px}
${H2}[data-x]::after{background-color:var(--hov,var(--nx-hover,color-mix(in srgb,currentColor 8%,transparent)));opacity:1}
${IN} :is(select,textarea,input:not(:where([type=checkbox],[type=radio],[type=range],[type=color],[type=file]))){color:inherit;background-color:${BG};border:${LINE};border-radius:var(--r,var(--nx-radius,4px))}
${IN} :is(select,textarea,input:not(:where([type=checkbox],[type=radio],[type=range],[type=color],[type=file]))):focus-visible{outline:2px solid var(--focus,var(--nx-focus,${ACC}));outline-offset:-1px}
${IN} select[size]:not([size="1"]){height:auto;padding:3px}
${IN} select[size]:not([size="1"]) option{padding:4px 8px;border-radius:var(--rs,var(--nx-radius-sm,2px))}
${IN} select[size]:not([size="1"]) option:hover{background-color:var(--hov,var(--nx-hover,transparent))}
${IN} select[size]:not([size="1"]) option:checked{background:${SEL} linear-gradient(${SEL},${SEL});color:var(--fg,var(--nx-ink,#242424));-webkit-text-fill-color:var(--fg,var(--nx-ink,#242424))}
`;

/** The title bar under the pointer, and whether the pointer is on its close mark; null anywhere else. */
function titleAt(e) {
  const h = e.composedPath()[0];
  if (!h || h.localName !== "h2" || !h.parentElement || !h.parentElement.matches(BOX)) return null;
  return { h, box: h.parentElement, close: h.getBoundingClientRect().right - e.clientX < MARK - 6 };
}

/** Close as Escape does, so a dialog that asks, restores or hands focus back on Escape does the same here. */
function dismiss(box) {
  if (box.localName === "dialog") return void box.close();
  const at = box.querySelector("button,input,select,textarea") || box;
  at.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true, composed: true }));
}

/** Move and close every dialog that opens under `root` (the Office frame). `signal` ends it with the frame. */
export function attachDialogFrame(root, signal) {
  const on = (type, fn) => root.addEventListener(type, fn, { capture: true, signal });
  let lit = null;
  const light = (h) => {
    if (lit && lit !== h) delete lit.dataset.x;
    if (h) h.dataset.x = "";
    lit = h;
  };
  let drag = null;
  on("pointerdown", (e) => {
    const t = e.button === 0 && titleAt(e);
    if (!t) return;
    // Keep the focus on the field the person was in.
    e.preventDefault();
    const at = (t.box.style.translate || "0px 0px").split(" ").map(parseFloat);
    drag = { ...t, id: e.pointerId, x: e.clientX, y: e.clientY, left: at[0] || 0, top: at[1] || 0, r: t.box.getBoundingClientRect() };
    t.h.setPointerCapture(e.pointerId);
  });
  on("pointermove", (e) => {
    if (!drag || e.pointerId !== drag.id) {
      const t = drag ? null : titleAt(e);
      if (t || lit) light(t && t.close ? t.h : null);
      return;
    }
    if (drag.close) return;
    // The title stays inside the frame, so a dialog can always be taken back.
    const f = root.getBoundingClientRect();
    const dx = Math.min(f.right - 60 - drag.r.left, Math.max(f.left + 60 - drag.r.right, e.clientX - drag.x));
    const dy = Math.min(f.bottom - 40 - drag.r.top, Math.max(f.top - drag.r.top, e.clientY - drag.y));
    drag.box.style.translate = `${drag.left + dx}px ${drag.top + dy}px`;
  });
  on("pointerup", (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const d = drag;
    drag = null;
    const r = d.h.getBoundingClientRect();
    const still = e.clientX > r.right - MARK + 6 && e.clientX < r.right + 8 && e.clientY > r.top - 8 && e.clientY < r.bottom + 8;
    if (d.close && still) dismiss(d.box);
  });
  on("pointercancel", () => (drag = null));
  on("pointerleave", () => light(null));
}
