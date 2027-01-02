// SPDX-License-Identifier: MIT
/**
 * What the xlsx rule dialogs (Manage Rules, Data Validation) share: one stylesheet in the element's shadow root,
 * a native modal <dialog> (focus stays inside it, Escape cancels, the opener's keys never reach the sheet), the
 * engine command call and the repaint that follows an edit. Lazy: loaded with the first dialog.
 */
import { applyChromePatch } from "./chrome-patch.js";

const STYLE = `
.xg-rd{position:fixed;inset:0;margin:auto;height:fit-content;width:min(680px,calc(100vw - 24px));max-height:calc(100vh - 24px);overflow:auto;box-sizing:border-box;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r2,var(--nx-radius-lg,6px));padding:16px 18px;background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));color:var(--fg,var(--nx-ink,#242424));box-shadow:var(--sh4,var(--nx-elev-4,0 8px 24px rgba(0,0,0,.28)));font:var(--t-md,var(--nx-text-md,13px))/1.4 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif))}
.xg-rd::backdrop{background:rgba(0,0,0,.25)}
.xg-rd h2{margin:0 0 10px;font-size:15px}
.xg-rd label{display:grid;gap:4px}
.xg-rd input:not([type=checkbox]):not([type=radio]),.xg-rd select,.xg-rd textarea{font:inherit;box-sizing:border-box;min-width:0;padding:3px 6px;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bds,var(--nx-border-strong,#8a8886));border-radius:var(--r,var(--nx-radius,4px))}
.xg-rd select,.xg-rd input:not([type=checkbox]):not([type=radio]){height:28px}
.xg-rd .bar{display:flex;gap:6px;flex-wrap:wrap;margin:8px 0}
.xg-rd .foot{display:flex;justify-content:flex-end;gap:6px;margin-top:12px}
.xg-rd button{height:28px;padding:0 12px;font:inherit;color:inherit;background:var(--nx-bg-subtle,var(--bg,#f3f2f1));border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px));cursor:pointer;transition:background-color var(--d1,var(--nx-dur-1,80ms)) linear}
.xg-rd button:disabled{opacity:.55;cursor:default}
.xg-rd button.ok{background:var(--acc,var(--nx-accent,#107c41));border-color:transparent;color:var(--acf,var(--nx-accent-contrast,#fff));font-weight:600}
.xg-rd :is(button,input,select,textarea,tr,[role=tab]):focus-visible{outline:2px solid var(--acc,var(--nx-accent,#107c41));outline-offset:1px}
.xg-rd .err{min-height:1.4em;margin:4px 0 0;color:var(--nx-danger,#b3261e);overflow-wrap:anywhere}
.xg-rd [hidden]{display:none!important}
.xg-rd .cfd{position:absolute;z-index:3;inset:0;display:grid;place-items:start center;padding-top:48px;background:rgba(0,0,0,.25)}
.xg-rd .cfd-b{display:grid;gap:10px;width:min(420px,92%);padding:16px;background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r2,6px);box-shadow:var(--sh4,0 8px 24px rgba(0,0,0,.28))}
.xg-rd .cfd h2{margin:0}
.xg-rd .cfd select,.xg-rd .cfd input:not([type=checkbox]){width:100%}
.xg-rd .cfd .cfd-chk{display:flex;align-items:center;gap:6px}
.xg-rd .cfd-h{margin:0;color:var(--mut,var(--nx-ink-muted,#605e5c));font-size:11px}
.xg-rd .cfd-e{margin:0;color:var(--nx-danger,#b3261e)}
.xg-rd .cfd-a{display:flex;justify-content:flex-end;gap:8px}
@media(prefers-reduced-motion:reduce){.xg-rd button{transition-duration:.01ms}}
`;

/** `Code: message` from the engine's refusals, as Excel would word it: the message alone. */
export const cleanMessage = (e) => String((e && e.message) || e).replace(/^[a-z][a-z_]*: /, "");

/** Where focus goes when a dialog closes: the grid, or its input proxy while editing is on. */
export function focusGrid(el) {
  const v = el.shadowRoot && el.shadowRoot.querySelector(".v");
  const target = (!el._readonly && el._nxpTa) || v;
  target && target.focus && target.focus({ preventScroll: true });
}

/** The focused element, through any shadow roots. */
function focused() {
  let n = document.activeElement;
  while (n?.shadowRoot?.activeElement) n = n.shadowRoot.activeElement;
  return n;
}

/** Run one engine command; its chrome patch (undo state, formula bar) is applied as for any edit. */
export async function runEdit(el, spec) {
  const raw = await el.document.applyEdit(JSON.stringify(spec));
  const patch = raw ? JSON.parse(raw) : null;
  if (patch && el._ch) applyChromePatch(el._ch, patch);
}

/** After the last command of a dialog action: repaint, tell the host, count it as activity. */
export function edited(el) {
  // The validation overlay (arrow, input message) re-reads the active cell when the document's mutation count moves.
  const d = el._d;
  if (d) d._nxMutGen = (d._nxMutGen | 0) + 1;
  el.shellAction("ui").catch((e) => el._emitError(e));
  el._tick();
  el.dispatchEvent(new CustomEvent("nitro-edit", { bubbles: true, composed: true }));
  el._dT?.touch?.();
}

/**
 * A native modal dialog in the element's shadow root. Resolves `done` when it closes (OK, Cancel or Escape);
 * the caller fills `dlg` and calls `dlg.close()`. Focus returns to the grid afterwards.
 */
export function openDialog(el, { testid, title, html }) {
  const sr = el.shadowRoot;
  if (!sr.querySelector("style[data-xg-rd]")) {
    const st = document.createElement("style");
    st.dataset.xgRd = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
  sr.querySelectorAll(`dialog[data-testid=${testid}]`).forEach((d) => d.remove());
  const dlg = document.createElement("dialog");
  dlg.className = "xg-rd";
  dlg.setAttribute("part", "dialog");
  dlg.dataset.testid = testid;
  // A dialog's controls are not the sheet: the viewer's arrow keys (xlsx-selection.js) skip anything under data-nx-ui.
  dlg.dataset.nxUi = "";
  dlg.setAttribute("aria-labelledby", `${testid}-t`);
  dlg.innerHTML = `<h2 id="${testid}-t">${title}</h2>${html}`;
  // Keys typed here belong to the dialog: not to the sheet or the ribbon behind it. Tab wraps inside the dialog.
  dlg.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key !== "Tab") return;
    const all = [...dlg.querySelectorAll("button,input,select,textarea,[tabindex]")].filter((x) => !x.disabled && x.tabIndex >= 0 && !x.closest("[hidden]"));
    if (!all.length) return;
    const at = all.indexOf(dlg.getRootNode().activeElement);
    const to = e.shiftKey ? (at <= 0 ? all.length - 1 : at - 1) : at === all.length - 1 ? 0 : at + 1;
    all[to].focus();
    e.preventDefault();
  });
  sr.appendChild(dlg);
  const before = focused();
  const done = new Promise((res) =>
    dlg.addEventListener("close", () => {
      // The browser reports the close a moment after it: a text box the person has gone to by then keeps the focus, or what
      // they type into it would land in the sheet.
      const now = focused();
      const taken = now !== before && !dlg.contains(now) && !!now?.matches?.("input,select,textarea,[contenteditable]");
      dlg.remove();
      if (!taken) focusGrid(el);
      res();
    }),
  );
  dlg.showModal();
  return { dlg, done };
}
