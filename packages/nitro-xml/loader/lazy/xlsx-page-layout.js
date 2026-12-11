// SPDX-License-Identifier: MIT
// The Page Layout tab's one dialog, lazy: Print Titles, the rows that repeat at the top of every printed page. The
// engine owns the rules (`page.print-titles:<rows>`: whole rows of this sheet only, an empty box clears the titles,
// one undo step); this file draws the box and says why a refusal happened.
import { hostAction } from "./autofilter.js";
import { cleanMessage, openDialog } from "./xlsx-dialog-kit.js";

const STYLE = `
.xg-pt{width:min(380px,calc(100vw - 24px))}
.xg-pt .hint{margin:4px 0 0;color:var(--mut,var(--nx-ink-muted,#605e5c))}
`;

/** `$2:$3` from a selection formula such as `Sheet1!$2:$3` or `'My Sheet'!$A$2:$XFD$3`; "" when the selection is not whole rows. */
export function rowsOfSelection(formula) {
  const ref = String(formula).slice(String(formula).lastIndexOf("!") + 1);
  const m = /^\$?(\d+):\$?(\d+)$/.exec(ref) || /^\$A\$(\d+):\$XFD\$(\d+)$/.exec(ref);
  return m ? `$${m[1]}:$${m[2]}` : "";
}

/** The titles the active sheet already has (`pt` in the setup its tab carries), else the selected whole rows, else nothing. */
async function suggestion(el) {
  const raw = el._ch?.querySelector('.t button[aria-current="true"]')?.dataset.pl;
  const have = raw ? JSON.parse(raw).pt : "";
  if (have) return have;
  return rowsOfSelection((await hostAction(el, "host-selection-formula")).formula);
}

/** Print Titles: a box for the rows to repeat. OK sends the command; a refusal is shown in the dialog and the box stays open. */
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
<p class="hint">Whole rows of this sheet, for example $1:$2. Leave empty to stop repeating rows.</p>
<p class="err" role="alert" data-testid="print-titles-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="print-titles-ok">OK</button><button type="button" data-testid="print-titles-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-pt");
  const rows = dlg.querySelector("input");
  const err = dlg.querySelector(".err");
  rows.value = start;
  const ok = dlg.querySelector(".ok");
  ok.addEventListener("click", async () => {
    try {
      await el.shellAction("cmd", `page.print-titles:${rows.value.trim()}`);
    } catch (e) {
      // The dialog stays open and says why (columns, a range that is not whole rows, another sheet).
      err.textContent = cleanMessage(e);
      rows.focus();
      return;
    }
    dlg.close();
  });
  rows.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      ok.click();
    }
  });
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
