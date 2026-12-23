// SPDX-License-Identifier: MIT
/**
 * Insert > Sparklines and Sparkline > Edit Data (#1466): the data the sparklines read and the cells they go in. Lazy: loaded
 * by `xlsx-rules.js` with the first use. The engine (`insertSparklines`, `setSparklines`) checks that the two ranges fit and
 * makes them as one undo step.
 */
import { hostAction } from "./autofilter.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";

const TITLES = { line: "Line Sparklines", column: "Column Sparklines", winloss: "Win/Loss Sparklines" };

const colName = (c) => {
  let s = "";
  for (let n = c + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
};
const colIndex = (s) => [...s].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0) - 1;

/**
 * What the dialog starts with for a selection: several cells are the data, and the cells beside them (to the right, or
 * below a single column) the place; one cell is the place.
 */
export function suggest(selection) {
  const m = /^([A-Z]+)(\d+)(?::([A-Z]+)(\d+))?$/.exec((selection || "").replace(/\$/g, "").split(",")[0]);
  if (!m) return { data: "", location: "" };
  const [c0, r0] = [colIndex(m[1]), Number(m[2])];
  const [c1, r1] = m[3] ? [colIndex(m[3]), Number(m[4])] : [c0, r0];
  if (c0 === c1 && r0 === r1) return { data: "", location: `${m[1]}${m[2]}` };
  const data = `${m[1]}${m[2]}:${m[3]}${m[4]}`;
  if (c0 === c1) return { data, location: `${m[1]}${r1 + 1}` };
  const beside = colName(c1 + 1);
  return { data, location: r0 === r1 ? `${beside}${r0}` : `${beside}${r0}:${beside}${r1}` };
}

/** `kind` for new sparklines; without it, the data of the ones at the active cell. */
export async function open(el, kind) {
  const ui = (await el.shellAction("ui")).ui || {};
  const tab = (ui.tabs || []).find((t) => t.active);
  const now = kind ? null : JSON.parse(el.shadowRoot.querySelector(".xg-root")?.dataset.spark || "null");
  if (!kind && !now?.data) return;
  const start = now || suggest(ui.selection);
  const at = kind ? null : await hostAction(el, "host-data-tool", JSON.stringify({ tool: "selection" }));
  const field = (label, testid) => `<label style="margin-bottom:8px">${label}<input type="text" autocomplete="off" spellcheck="false" data-testid="${testid}"></label>`;
  const { dlg, done } = openDialog(el, {
    testid: "sparkline-dialog",
    title: kind ? TITLES[kind] : "Edit Sparklines",
    html: `${now?.one ? '<p style="margin:0 0 8px">These sparklines no longer stand side by side, so this changes the one in the selected cell.</p>' : ""}${field("Data range, for example B2:M8", "sparkline-data")}${field("Cells to put them in, one for each row or column of data", "sparkline-location")}<p class="err" role="alert" data-testid="sparkline-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="sparkline-ok">OK</button><button type="button" data-testid="sparkline-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(380px,calc(100vw - 24px))";
  const $ = (id) => dlg.querySelector(`[data-testid=${id}]`);
  const [data, location, okBtn] = [$("sparkline-data"), $("sparkline-location"), $("sparkline-ok")];
  data.value = start.data;
  location.value = start.location;
  $("sparkline-cancel").addEventListener("click", () => dlg.close());
  let busy = false;
  okBtn.addEventListener("click", async () => {
    // One press is one edit, however long it takes.
    if (busy) return;
    busy = true;
    $("sparkline-error").textContent = "";
    try {
      const ranges = { sheet: tab ? tab.index : 0, data: data.value, location: location.value };
      await runEdit(el, kind ? { command: "insertSparklines", kind, ...ranges } : { command: "setSparklines", row: at.row, col: at.col, one: now.one, ...ranges });
      dlg.close();
      edited(el);
    } catch (e) {
      $("sparkline-error").textContent = cleanMessage(e);
    } finally {
      busy = false;
    }
  });
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      okBtn.click();
    }
  });
  (data.value && kind ? location : data).select();
  return done;
}
