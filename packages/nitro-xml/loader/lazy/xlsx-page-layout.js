// SPDX-License-Identifier: MIT
// The Page Layout tab's one dialog, lazy: Print Titles, the rows that repeat at the top and the columns that repeat at the
// left of every printed page. The engine owns the rules (`page.print-titles-set:{"rows","cols"}`: whole rows / whole columns
// of this sheet only, an empty box clears that field, both fields are one undo step); this file draws the boxes and says why
// a refusal happened.
import { hostAction } from "./autofilter.js";
import { cleanMessage, openDialog } from "./xlsx-dialog-kit.js";

const STYLE = `
.xg-pt{width:min(380px,calc(100vw - 24px))}
.xg-pt label{display:block;margin-top:6px}
.xg-pt .hint{margin:4px 0 0;color:var(--mut,var(--nx-ink-muted,#605e5c))}
`;

/** `$2:$3` from a selection formula such as `Sheet1!$2:$3` or `'My Sheet'!$A$2:$XFD$3`; "" when the selection is not whole rows. */
export function rowsOfSelection(formula) {
  const ref = String(formula).slice(String(formula).lastIndexOf("!") + 1);
  const m = /^\$?(\d+):\$?(\d+)$/.exec(ref) || /^\$A\$(\d+):\$XFD\$(\d+)$/.exec(ref);
  return m ? `$${m[1]}:$${m[2]}` : "";
}

/** `$B:$C` from a selection formula such as `Sheet1!$B:$C` or `Sheet1!$B$1:$C$1048576`; "" when the selection is not whole columns. */
export function colsOfSelection(formula) {
  const ref = String(formula).slice(String(formula).lastIndexOf("!") + 1);
  const m = /^\$?([A-Z]+):\$?([A-Z]+)$/i.exec(ref) || /^\$([A-Z]+)\$1:\$([A-Z]+)\$1048576$/i.exec(ref);
  return m ? `$${m[1].toUpperCase()}:$${m[2].toUpperCase()}` : "";
}

/** What the active sheet already repeats (`pt`, `pc`, `pe` in the setup its tab carries), else the selected whole rows or columns. */
async function suggestion(el) {
  const raw = el._ch?.querySelector('.t button[aria-current="true"]')?.dataset.pl;
  const have = raw ? JSON.parse(raw) : {};
  if (have.pt || have.pc || have.pe) return { rows: have.pt || "", cols: have.pc || "", unreadable: have.pe || "" };
  const formula = (await hostAction(el, "host-selection-formula")).formula;
  return { rows: rowsOfSelection(formula), cols: colsOfSelection(formula), unreadable: "" };
}

/** Print Titles: a box each for the rows and the columns to repeat. OK sends one command; a refusal is shown in the dialog and the box stays open. */
export async function openPrintTitles(el) {
  const sr = el.shadowRoot;
  if (!sr.querySelector("style[data-xg-pt]")) {
    const st = document.createElement("style");
    st.dataset.xgPt = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
  const start = await suggestion(el);
  const { dlg, done } = openDialog(el, {
    testid: "print-titles-dialog",
    title: "Page Setup: Print Titles",
    html: `<label>Rows to repeat at top:<input type="text" spellcheck="false" autocomplete="off" data-testid="print-titles-rows"></label>
<label>Columns to repeat at left:<input type="text" spellcheck="false" autocomplete="off" data-testid="print-titles-cols"></label>
<p class="hint">Whole rows (for example $1:$2) and whole columns (for example $A:$A) of this sheet. Leave a box empty to stop repeating it.</p>
<p class="err" role="alert" data-testid="print-titles-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="print-titles-ok">OK</button><button type="button" data-testid="print-titles-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-pt");
  const rows = dlg.querySelector("[data-testid=print-titles-rows]");
  const cols = dlg.querySelector("[data-testid=print-titles-cols]");
  const err = dlg.querySelector(".err");
  rows.value = start.rows;
  cols.value = start.cols;
  // The file's own name could not be read (it is not rows or columns of this sheet): say so; OK replaces it with what is typed.
  if (start.unreadable) err.textContent = `The print titles in this file cannot be read (${start.unreadable}). OK replaces them with what is typed here.`;
  const ok = dlg.querySelector(".ok");
  ok.addEventListener("click", async () => {
    try {
      await el.shellAction("cmd", `page.print-titles-set:${JSON.stringify({ rows: rows.value.trim(), cols: cols.value.trim() })}`);
    } catch (e) {
      // The dialog stays open and says why (a range that is not whole rows or columns, another sheet).
      err.textContent = cleanMessage(e);
      rows.focus();
      return;
    }
    dlg.close();
  });
  for (const box of [rows, cols]) {
    box.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        ok.click();
      }
    });
  }
  dlg.querySelector("[data-testid=print-titles-cancel]").addEventListener("click", () => dlg.close());
  rows.focus();
  rows.select();
  await done;
}

export function attach(el) {
  if (el._nxPageLayoutTab) return;
  el._nxPageLayoutTab = 1;
  const inner = el.shellAction.bind(el);
  el.shellAction = async (op, arg = "") => {
    if (op === "cmd" && arg === "page.print-titles-dialog") {
      await openPrintTitles(el);
      return { ui: null };
    }
    return inner(op, arg);
  };
}
