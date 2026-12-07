// SPDX-License-Identifier: MIT
// PivotTables are read-only: typing into one is refused by the engine with Excel's own message
// ("We can't change this part of the PivotTable."). The refusal travels in the key's or command's
// result (`pe`), so it never rejects a request. Here it is shown in a message box and sent to the
// host as a `nitro-error`; the cell is left as it was. Lazy chunk: off the eager brotli budget.
import { openDialog } from "./xlsx-dialog-kit.js";

const CODE = "pivot_cell_read_only";

/** Message box for one refusal; resolves when it is dismissed. */
export function showPivotRefusal(el, pe) {
  el._emitError(Object.assign(new Error(pe.message), { code: pe.code }));
  const { dlg, done } = openDialog(el, {
    testid: "pivot-refusal",
    title: "PivotTable",
    html: `<p data-testid="pivot-refusal-message" role="alert"></p><div class="foot"><button type="button" class="ok" data-testid="pivot-refusal-ok">OK</button></div>`,
  });
  dlg.querySelector("[data-testid=pivot-refusal-message]").textContent = pe.message;
  const ok = dlg.querySelector("[data-testid=pivot-refusal-ok]");
  ok.addEventListener("click", () => dlg.close());
  ok.focus();
  return done;
}

const refused = (r) => !!(r && r.pe && r.pe.code === CODE);

export function attach(el) {
  const doc = el._d || el.document;
  if (doc && doc.editorKey && !doc._nxPivotKey) {
    doc._nxPivotKey = 1;
    const innerKey = doc.editorKey.bind(doc);
    doc.editorKey = async (ev, mac) => {
      const res = await innerKey(ev, mac);
      if (refused(res)) void showPivotRefusal(el, res.pe);
      return res;
    };
  }
  if (!el._nxPivotShell) {
    el._nxPivotShell = 1;
    const innerShell = el.shellAction.bind(el);
    el.shellAction = async (op, arg = "") => {
      const res = await innerShell(op, arg);
      if (op === "formula-commit" && refused(res)) void showPivotRefusal(el, res.pe);
      return res;
    };
  }
}
