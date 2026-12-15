// SPDX-License-Identifier: MIT
/**
 * Format as Table (#1145): Excel's "Create Table" dialog (range, "My table has headers") behind Ctrl+T, Insert > Table
 * and Home > Format as Table (a style picked inside an existing table restyles it at once), and Convert to Range.
 * Nothing reaches the sheet until OK; OK is one undo step. The engine
 * decides what is allowed (a range over another table, merged cells or a PivotTable is refused with Excel's words) and
 * the dialog shows its message. Lazy: loaded with the first use.
 */
import { hostAction } from "./autofilter.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";

const STYLE = `
.xg-tbd{width:min(380px,calc(100vw - 24px))}
.xg-tbd .row{display:grid;gap:4px}
.xg-tbd .chk{display:flex;align-items:center;gap:6px;margin-top:10px}
`;
const asJson = (r) => (typeof r === "string" ? JSON.parse(r) : r);

function addStyle(el) {
  const sr = el.shadowRoot;
  if (sr.querySelector("style[data-xg-tbd]")) return;
  const st = document.createElement("style");
  st.dataset.xgTbd = "";
  st.textContent = STYLE;
  sr.appendChild(st);
}

/** A one-button message: why a table command was refused, in the engine's words. */
async function alertDialog(el, title, message) {
  addStyle(el);
  const { dlg, done } = openDialog(el, {
    testid: "table-alert",
    title,
    html: `<p class="err" role="alert" data-testid="table-alert-message"></p><div class="foot"><button type="button" class="ok" data-testid="table-alert-ok">OK</button></div>`,
  });
  dlg.classList.add("xg-tbd");
  dlg.querySelector("[data-testid=table-alert-message]").textContent = message;
  const ok = dlg.querySelector("[data-testid=table-alert-ok]");
  ok.addEventListener("click", () => dlg.close());
  ok.focus();
  await done;
}

/** Ctrl+T / Insert > Table / Home > Format as Table: ask for the range and headers, then create the table. */
export async function open(el, { style } = {}) {
  let found;
  try {
    // A style picked while the cursor is in a table restyles that table (one undo step), as in Excel: no dialog.
    if (style) {
      const at = asJson(await hostAction(el, "host-table-detect", JSON.stringify({ onlyTable: true })));
      if (at.table) {
        await runEdit(el, { command: "setTableStyle", sheet: at.sheet, row: at.row, col: at.col, style });
        edited(el);
        return;
      }
    }
    found = asJson(await hostAction(el, "host-table-detect", ""));
  } catch (e) {
    return alertDialog(el, "Create Table", cleanMessage(e));
  }
  addStyle(el);
  const { dlg, done } = openDialog(el, {
    testid: "table-dialog",
    title: "Create Table",
    html: `
    <div class="row"><label for="tb-range">Where is the data for your table?</label><input id="tb-range" data-testid="table-range" autocomplete="off" spellcheck="false"></div>
    <label class="chk"><input type="checkbox" id="tb-headers" data-testid="table-headers"> My table has headers</label>
    <p class="err" role="alert" data-testid="table-error"></p>
    <div class="foot"><button type="button" class="ok" data-testid="table-ok">OK</button><button type="button" data-testid="table-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-tbd");
  const range = dlg.querySelector("#tb-range");
  const headers = dlg.querySelector("#tb-headers");
  const err = dlg.querySelector("[data-testid=table-error]");
  const ok = dlg.querySelector("[data-testid=table-ok]");
  let sheet = found.sheet;
  range.value = found.range;
  headers.checked = !!found.hasHeaders;
  // Typing another range asks the engine again: it re-detects the header row and repeats any refusal.
  let seq = 0;
  range.addEventListener("change", async () => {
    const mine = ++seq;
    ok.disabled = true;
    try {
      const again = asJson(await hostAction(el, "host-table-detect", JSON.stringify({ range: range.value.trim().replace(/^=/, "").replace(/\$/g, "") })));
      if (mine !== seq) return;
      sheet = again.sheet;
      range.value = again.range;
      headers.checked = !!again.hasHeaders;
      err.textContent = "";
    } catch (e) {
      if (mine === seq) err.textContent = cleanMessage(e);
    } finally {
      if (mine === seq) ok.disabled = false;
    }
  });
  dlg.querySelector("[data-testid=table-cancel]").addEventListener("click", () => dlg.close());
  ok.addEventListener("click", async () => {
    ok.disabled = true;
    err.textContent = "";
    try {
      const spec = { command: "createTable", sheet, range: range.value.trim().replace(/^=/, "").replace(/\$/g, ""), headers: headers.checked };
      if (style) spec.style = style;
      await runEdit(el, spec);
      edited(el);
      dlg.close();
    } catch (e) {
      err.textContent = cleanMessage(e);
      ok.disabled = false;
    }
  });
  // Enter in the range box is OK, as in Excel.
  range.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      range.dispatchEvent(new Event("change"));
      ok.click();
    }
  });
  ok.focus();
  await done;
}

/** Table > Convert to Range: the table under the active cell becomes plain cells that keep its look. */
export async function convertToRange(el) {
  let at;
  try {
    at = asJson(await hostAction(el, "host-table-detect", JSON.stringify({ onlyTable: true })));
  } catch (e) {
    return alertDialog(el, "Convert to Range", cleanMessage(e));
  }
  if (!at.table) return alertDialog(el, "Convert to Range", "Select a cell inside a table first.");
  try {
    await runEdit(el, { command: "convertTableToRange", sheet: at.sheet, row: at.row, col: at.col });
    edited(el);
  } catch (e) {
    await alertDialog(el, "Convert to Range", cleanMessage(e));
  }
}
