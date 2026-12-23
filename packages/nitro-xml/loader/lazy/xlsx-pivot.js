// SPDX-License-Identifier: MIT
// The cells of a PivotTable can't be typed over, and a protected sheet's locked cells can't either: a change there is refused by the engine with
// Excel's own message ("We can't change this part of the PivotTable."). The refusal travels in the key's or command's
// result (`pe`), so it never rejects a request. Here it is shown in a message box and sent to the
// host as a `nitro-error`; the cell is left as it was. Lazy chunk: off the eager brotli budget.
import { cleanMessage, openDialog } from "./xlsx-dialog-kit.js";

const PROTECTED = "sheet_protected";
const boxOpen = (el) => !!el.shadowRoot?.querySelector("dialog[data-testid=protected-refusal]");

/** Message box for one refusal; resolves when it is dismissed. */
export function showPivotRefusal(el, pe) {
  const locked = pe.code === PROTECTED;
  // Several edits of one gesture (a drag, a multi-range Delete) can each be refused: one box says it.
  if (locked && boxOpen(el)) return Promise.resolve();
  const { dlg, done } = openDialog(el, {
    testid: locked ? "protected-refusal" : "pivot-refusal",
    title: locked ? "Protected sheet" : "PivotTable",
    html: `<p data-testid="pivot-refusal-message" role="alert"></p><div class="foot"><button type="button" class="ok" data-testid="pivot-refusal-ok">OK</button></div>`,
  });
  dlg.querySelector("[data-testid=pivot-refusal-message]").textContent = cleanMessage(pe);
  el._emitError(pe instanceof Error ? pe : Object.assign(new Error(pe.message), { code: pe.code }));
  const ok = dlg.querySelector("[data-testid=pivot-refusal-ok]");
  ok.addEventListener("click", () => dlg.close());
  ok.focus();
  return done;
}

const refused = (r) => !!(r && r.pe && /^(pivot_|sheet_protected$)/.test(r.pe.code));

/** Field buttons and fold boxes of a report, by mouse and by Alt+Down (`xlsx-pivot-tools.js`, loaded on the first use). */
function attachPresses(el) {
  const sr = el.shadowRoot;
  if (!sr || el._nxPivotPress) return;
  el._nxPivotPress = 1;
  const st = document.createElement("style");
  st.textContent = ".xg-pv-field,.xg-pv-drill{pointer-events:auto;cursor:pointer!important}.xg-dd.xg-pv:hover{border-color:var(--nx-accent,#217346)}";
  sr.appendChild(st);
  const tools = () => import("./xlsx-pivot-tools.js");
  const fail = (e) => el._emitError(e);
  // On the press, like the grid's own: the cell under the box is not selected by it.
  sr.addEventListener(
    "pointerdown",
    (e) => {
      const node = e.button === 0 && e.composedPath()[0]?.closest?.(".xg-pv-field,.xg-pv-drill");
      if (!node) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      tools().then((m) => m.press(el, node)).catch(fail);
    },
    true,
  );
  for (const type of ["mousedown", "click", "dblclick"]) {
    sr.addEventListener(type, (e) => e.composedPath()[0]?.closest?.(".xg-pv-field,.xg-pv-drill") && e.stopImmediatePropagation(), true);
  }
  sr.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "ArrowDown" || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      if (!sr.querySelector(".xg-root")?.dataset.pivotState || sr.querySelector(".xfb-editing")) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      tools().then((m) => m.openAtActive(el)).catch(fail);
    },
    true,
  );
}

export function attach(el) {
  attachPresses(el);
  // A drag, a menu or a pane that only reports its refused edit gets the box too; a dialog shows the text in itself.
  if (!el._nxProtectSay) {
    el._nxProtectSay = 1;
    el.addEventListener("error", ({ detail: e }) => {
      if (e && e.code === PROTECTED && !boxOpen(el)) void showPivotRefusal(el, e);
    });
  }
  const doc = el._d || el.document;
  if (doc && doc.editorKey && !doc._nxPivotKey) {
    doc._nxPivotKey = 1;
    const innerKey = doc.editorKey.bind(doc);
    doc.editorKey = async (ev, mac) => {
      const res = await innerKey(ev, mac);
      // A double-click on a number of a PivotTable lists the rows behind it, as in Excel; on any other cell of it the change is refused.
      if (refused(res)) {
        const listed = el._nxDbl && res.pe.code !== PROTECTED ? import("./xlsx-pivot-tools.js").then((m) => m.details(el)) : Promise.resolve(false);
        void listed.then((ok) => ok || showPivotRefusal(el, res.pe)).catch((e) => el._emitError(e));
      }
      return res;
    };
  }
  if (!el._nxPivotShell) {
    el._nxPivotShell = 1;
    const innerShell = el.shellAction.bind(el);
    el.shellAction = async (op, arg = "") => {
      const res = await innerShell(op, arg);
      if (refused(res)) void showPivotRefusal(el, res.pe);
      return res;
    };
  }
}
