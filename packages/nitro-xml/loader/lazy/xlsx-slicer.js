// SPDX-License-Identifier: MIT
/**
 * Insert > Slicer, the Slicer tab and the menu a slicer's right click opens (#1466). Lazy: loaded by `xlsx-rules.js` with
 * the first `insert.slicer` or `slicer.*` command. Every change is one `insertSlicer` / `setSlicer` / `deleteSlicer` edit.
 */
import { hostAction } from "./autofilter.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const TITLE = "Slicer";
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
/** The selected slicer as the grid reports it, or null. */
export const stateOf = (el) => {
  const raw = el.shadowRoot?.querySelector(".xg-root")?.dataset.slicerState;
  return raw ? JSON.parse(raw) : null;
};
const check = (label, testid, on, value) =>
  `<label style="display:flex;align-items:center;gap:8px;padding:3px 0"><input type="checkbox" data-testid="${testid}"${value === undefined ? "" : ` value="${esc(value)}"`}${on ? " checked" : ""}>${esc(label)}</label>`;
const foot = (id) => `<p class="err" role="alert" data-testid="${id}-error"></p><div class="foot"><button type="button" class="ok" data-testid="${id}-ok">OK</button><button type="button" data-testid="${id}-cancel">Cancel</button></div>`;

async function change(el, spec) {
  await runEdit(el, spec);
  edited(el);
}

/** OK and Enter run `save` once at a time and close the dialog; a refusal is shown in it. */
function wire(dlg, id, save) {
  const $ = (t) => dlg.querySelector(`[data-testid=${t}]`);
  const ok = $(`${id}-ok`);
  let busy = false;
  $(`${id}-cancel`).addEventListener("click", () => dlg.close());
  ok.addEventListener("click", async () => {
    if (busy) return;
    busy = true;
    $(`${id}-error`).textContent = "";
    try {
      await save($);
      dlg.close();
    } catch (e) {
      $(`${id}-error`).textContent = cleanMessage(e);
    } finally {
      busy = false;
    }
  });
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      ok.click();
    }
  });
  return $;
}

/** Insert Slicers: a tick for each column of the table (or field of the PivotTable) under the active cell. */
async function insertDialog(el) {
  const from = await hostAction(el, "host-data-tool", JSON.stringify({ tool: "slicer-source" }));
  if (!from.fields) return alertBox(el, TITLE, from.message);
  const { dlg, done } = openDialog(el, {
    testid: "slicer-insert",
    title: "Insert Slicers",
    html: `<p style="margin:0 0 6px">Add filter buttons for these fields of ${esc(from.name)}:</p>
<div data-testid="slicer-fields" role="group" aria-label="Fields" style="max-height:260px;overflow:auto;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:4px;padding:4px 8px">${from.fields.map((f, i) => check(f, `slicer-field-${i}`, false, f)).join("")}</div>${foot("slicer")}`,
  });
  dlg.style.width = "min(320px,calc(100vw - 24px))";
  const $ = wire(dlg, "slicer", async () => {
    const fields = [...dlg.querySelectorAll("[data-testid=slicer-fields] input:checked")].map((c) => c.value);
    await change(el, { command: "insertSlicer", ...from.at, fields });
  });
  $("slicer-field-0").focus();
  return done;
}

/** Slicer Settings: caption, header, order and what happens to buttons with no rows left. */
async function settingsDialog(el, now) {
  const radio = (name, value, label, on) => `<label style="display:flex;align-items:center;gap:8px;padding:2px 0"><input type="radio" name="${name}" value="${value}" data-testid="slicer-${value}"${on ? " checked" : ""}>${label}</label>`;
  const { dlg, done } = openDialog(el, {
    testid: "slicer-settings",
    title: "Slicer Settings",
    html: `<label>Caption<input type="text" maxlength="255" autocomplete="off" data-testid="slicer-caption"></label>${check("Display header", "slicer-header", now.showCaption)}
<div role="radiogroup" aria-label="Order" style="margin-top:8px"><b>Order</b>${radio("sl-order", "ascending", "A to Z, smallest first", !now.descending)}${radio("sl-order", "descending", "Z to A, largest first", now.descending)}</div>
<div style="margin-top:8px"><b>Buttons with no rows left by other filters</b>${check("Dim them", "slicer-dim", now.crossFilter !== "none")}${check("Show them last", "slicer-last", now.crossFilter === "showItemsWithDataAtTop")}${now.pivots ? check("Hide them", "slicer-hide", now.hideNoData) : ""}</div>${foot("slicer")}`,
  });
  dlg.style.width = "min(360px,calc(100vw - 24px))";
  const $ = wire(dlg, "slicer", async ($) => {
    const spec = {
      caption: $("slicer-caption").value,
      showCaption: $("slicer-header").checked,
      descending: $("slicer-descending").checked,
      crossFilter: !$("slicer-dim").checked ? "none" : $("slicer-last").checked ? "showItemsWithDataAtTop" : "showItemsWithNoData",
    };
    if (now.pivots) spec.hideNoData = $("slicer-hide").checked;
    if (Object.keys(spec).some((k) => spec[k] !== now[k])) await change(el, { command: "setSlicer", name: now.name, ...spec });
  });
  $("slicer-caption").value = now.caption;
  const hide = $("slicer-hide");
  const dim = () => {
    $("slicer-dim").disabled = !!hide?.checked;
    $("slicer-last").disabled = !$("slicer-dim").checked || !!hide?.checked;
  };
  $("slicer-dim").addEventListener("change", dim);
  hide?.addEventListener("change", dim);
  dim();
  $("slicer-caption").select();
  return done;
}

/** `insert.slicer`, and `slicer.<what>[=value]` for the selected slicer. */
export async function run(el, id) {
  if (id === "insert.slicer") return insertDialog(el);
  const now = stateOf(el);
  if (!now) return alertBox(el, TITLE, "Select a slicer first.");
  const [what, value] = id.slice("slicer.".length).split("=");
  const spec = {
    columns: () => ({ columns: Number(value) }),
    style: () => ({ style: value }),
    header: () => ({ showCaption: !now.showCaption }),
    sort: () => ({ descending: value === "descending" }),
  }[what];
  if (what === "settings") return settingsDialog(el, now);
  if (what === "clear" || what === "multi") return el._nxSlicer({ do: what, name: now.name });
  if (what === "delete") return change(el, { command: "deleteSlicer", name: now.name });
  if (!spec) throw new Error(`No slicer command ${id}`);
  const next = spec();
  // Picking what it already is changes nothing.
  if (Object.keys(next).every((k) => next[k] === now[k])) return;
  return change(el, { command: "setSlicer", name: now.name, ...next });
}

/** The right-click menu of the selected slicer. */
export const menuItems = (now, cmd) => [
  { label: "Clear Filter", id: "slicer-menu-clear", run: () => cmd("slicer.clear") },
  { label: "Multi-Select", id: "slicer-menu-multi", run: () => cmd("slicer.multi") },
  "-",
  { label: "Sort A to Z", id: "slicer-menu-asc", disabled: !now.descending, run: () => cmd("slicer.sort=ascending") },
  { label: "Sort Z to A", id: "slicer-menu-desc", disabled: now.descending, run: () => cmd("slicer.sort=descending") },
  "-",
  { label: "Slicer Settings…", id: "slicer-menu-settings", run: () => cmd("slicer.settings") },
  { label: `Remove "${now.caption}"`, id: "slicer-menu-delete", run: () => cmd("slicer.delete") },
];
