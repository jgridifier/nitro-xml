// SPDX-License-Identifier: MIT
/**
 * PivotTables (#624): Insert > PivotTable, what the PivotTable tabs do, and the menu a field's button opens. Lazy: loaded by
 * `xlsx-rules.js` with the first of these commands, by `xlsx-pivot.js` with the first press in a report, and by the Fields
 * pane (`xlsx-pivot-pane.js`). The engine works every report out and writes it, each change as one undo step.
 */
import { hostAction } from "./autofilter.js";
import { confirmReplace } from "./xlsx-clip-ui.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const TITLE = "PivotTable";
export const query = (el, spec) => hostAction(el, "host-data-tool", JSON.stringify(spec));
const grid = (el) => el.shadowRoot && el.shadowRoot.querySelector(".xg-root");
/** The PivotTable under the active cell as the grid reports it, or null. */
export const stateOf = (el) => {
  const raw = grid(el)?.dataset.pivotState;
  return raw ? JSON.parse(raw) : null;
};
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
/** A cell or a range, with or without its sheet: `Sheet1!$A$1:$D$20`. */
const absolute = (ref) => ref.replace(/\$?([A-Z]{1,3})\$?(\d+)/g, (m, c, r, at, all) => (/[A-Za-z0-9_.]/.test(all[at - 1] || "") && all[at - 1] !== "!" ? m : `$${c}$${r}`));

/** Runs one PivotTable command, asking first when the report would cover other cells. False when nothing was changed. */
export async function change(el, spec) {
  try {
    await runEdit(el, spec);
  } catch (e) {
    if (!/pivot_would_overwrite/.test(`${e && e.code} ${e && e.message}`)) throw e;
    if (!(await confirmReplace(el, TITLE))) return false;
    await runEdit(el, { ...spec, replace: true });
  }
  edited(el);
  return true;
}
/** `change` for a press that has no dialog to show a refusal in. */
export async function tell(el, spec) {
  try {
    return await change(el, spec);
  } catch (e) {
    await alertBox(el, TITLE, cleanMessage(e));
    return false;
  }
}

// ---- Insert > PivotTable, Change Data Source ----

async function sourceDialog(el, { title, testid, source, place, ok }) {
  const { dlg, done } = openDialog(el, {
    testid,
    title,
    html: `<label style="margin-bottom:10px">Table or range with the data, column names in its first row<input type="text" autocomplete="off" spellcheck="false" data-testid="pivot-source"></label>
${place ? `<div role="radiogroup" aria-label="Where to put the PivotTable" style="margin-bottom:8px"><p style="margin:0 0 4px">Where should the PivotTable go?</p>
<label style="display:flex;align-items:center;gap:6px;padding:2px 0"><input type="radio" name="pv-to" value="new" checked data-testid="pivot-to-new">New worksheet</label>
<label style="display:flex;align-items:center;gap:6px;padding:2px 0"><input type="radio" name="pv-to" value="here" data-testid="pivot-to-existing">Existing worksheet, at cell<input type="text" autocomplete="off" spellcheck="false" aria-label="Cell for the PivotTable" data-testid="pivot-location" style="flex:1"></label></div>` : ""}
<p class="err" role="alert" data-testid="pivot-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="pivot-ok">OK</button><button type="button" data-testid="pivot-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(420px,calc(100vw - 24px))";
  const $ = (id) => dlg.querySelector(`[data-testid=${id}]`);
  const [from, okBtn, err] = [$("pivot-source"), $("pivot-ok"), $("pivot-error")];
  from.value = source;
  const at = $("pivot-location");
  // Typing a cell is choosing the existing worksheet.
  at && at.addEventListener("input", () => ($("pivot-to-existing").checked = true));
  $("pivot-cancel").addEventListener("click", () => dlg.close());
  let busy = false;
  okBtn.addEventListener("click", async () => {
    // One press is one edit, however long it takes.
    if (busy) return;
    busy = true;
    err.textContent = "";
    try {
      const to = at && $("pivot-to-existing").checked ? at.value.trim() : "new";
      if (at && !to) {
        err.textContent = "Type the cell for the PivotTable, for example G3.";
        at.focus();
      } else if (await ok(from.value.trim(), to)) dlg.close();
    } catch (e) {
      err.textContent = cleanMessage(e);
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
  from.select();
  return done;
}

async function insert(el) {
  let source = "";
  let where = { sheet: 0, row: 0, col: 0 };
  try {
    const s = await query(el, { tool: "pivot-source" });
    source = absolute(s.source);
    where = s;
  } catch {
    // No data around the active cell: the person types the range.
    where = await query(el, { tool: "selection" });
  }
  const { sheet, row, col } = where;
  return sourceDialog(el, {
    title: "PivotTable from table or range",
    testid: "pivot-create",
    source,
    place: true,
    ok: (from, to) => change(el, { command: "createPivotTable", sheet, row, col, source: from, to }),
  });
}

async function changeSource(el, at) {
  const p = await query(el, { tool: "pivot" });
  return sourceDialog(el, {
    title: "Change PivotTable Data Source",
    testid: "pivot-change-source",
    source: absolute(p.source || ""),
    ok: (source) => change(el, { ...at, source }),
  });
}

// ---- the menu of a field button ----

/** The fields a button stands for (one for each level under "Row Labels"), one of them on show. */
export async function fieldMenu(el, { pivot, sheet, fields, field, anchor }) {
  const info = await query(el, { tool: "pivot", pivot });
  let at = field ?? fields[0];
  const { dlg, done } = openDialog(el, {
    testid: "pivot-field-menu",
    title: "",
    html: `<label class="pf" ${fields.length > 1 ? "" : "hidden"} style="margin-bottom:6px">Select field<select data-testid="pivot-menu-field">${fields.map((f) => `<option value="${f}"${f === at ? " selected" : ""}>${esc(info.fields[f].name)}</option>`).join("")}</select></label>
<div class="bar" style="margin:0 0 8px"><button type="button" data-sort="ascending" data-testid="pivot-sort-asc">Sort A to Z</button><button type="button" data-sort="descending" data-testid="pivot-sort-desc">Sort Z to A</button></div>
<label style="margin-bottom:6px"><input type="search" placeholder="Search" aria-label="Search items" data-testid="pivot-menu-search"></label>
<div class="items" role="group" aria-label="Items to show" style="max-height:min(260px,40vh);overflow:auto;padding:4px 6px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px))"></div>
<p class="err" role="alert" data-testid="pivot-menu-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="pivot-menu-ok">OK</button><button type="button" data-testid="pivot-menu-cancel">Cancel</button></div>`,
  });
  const $ = (q) => dlg.querySelector(q);
  $("h2").hidden = true;
  dlg.style.width = "min(272px,calc(100vw - 16px))";
  dlg.style.padding = "10px 12px";
  // A dropdown, not a box in the middle: under the button that opened it, and a press beside it puts it away.
  if (anchor) {
    const w = dlg.offsetWidth;
    const h = dlg.offsetHeight;
    dlg.style.inset = "auto";
    dlg.style.margin = "0";
    dlg.style.left = `${Math.max(8, Math.min(anchor.left, innerWidth - w - 8))}px`;
    dlg.style.top = `${Math.max(8, Math.min(anchor.bottom + 2, innerHeight - h - 8))}px`;
  }
  dlg.addEventListener("pointerdown", (e) => {
    if (e.target !== dlg) return;
    const b = dlg.getBoundingClientRect();
    if (e.clientX < b.left || e.clientX > b.right || e.clientY < b.top || e.clientY > b.bottom) dlg.close();
  });
  const err = $(".err");
  const box = $(".items");
  const search = $("[type=search]");
  const spec = { command: "setPivotTable", sheet, pivot };
  let items = [];
  let shown = new Set();
  const say = (e) => (err.textContent = cleanMessage(e));
  const key = () => info.fields[at].name;
  const row = (label, testid, on, some) => {
    const l = document.createElement("label");
    l.style.cssText = "display:flex;align-items:center;gap:6px;padding:2px 0;cursor:pointer";
    const c = document.createElement("input");
    c.type = "checkbox";
    c.checked = on;
    c.indeterminate = !!some;
    c.dataset.testid = testid;
    const s = document.createElement("span");
    s.style.cssText = "overflow:hidden;text-overflow:ellipsis;white-space:nowrap";
    s.textContent = label;
    l.append(c, s);
    return [l, c];
  };
  /** The most items put in the list at once; the rest is reached through Search. */
  const CAP = 500;
  const draw = () => {
    const want = search.value.trim().toLowerCase();
    const found = want ? items.filter((i) => i.text.toLowerCase().includes(want)) : items;
    const on = found.filter((i) => shown.has(i.code)).length;
    const [all, allBox] = row(want ? "(Select All Search Results)" : "(Select All)", "pivot-item-all", found.length > 0 && on === found.length, on > 0 && on < found.length);
    allBox.addEventListener("change", () => {
      for (const i of found) allBox.checked ? shown.add(i.code) : shown.delete(i.code);
      draw();
      box.querySelector("input").focus();
    });
    const rows = found.slice(0, CAP).map((i, n) => {
      const [l, c] = row(i.text, `pivot-item-${n}`, shown.has(i.code));
      c.addEventListener("change", () => {
        c.checked ? shown.add(i.code) : shown.delete(i.code);
        const left = found.filter((x) => shown.has(x.code)).length;
        allBox.checked = left === found.length;
        allBox.indeterminate = left > 0 && left < found.length;
        ready();
      });
      return l;
    });
    if (found.length > CAP) {
      const more = document.createElement("p");
      more.style.margin = "4px 0 0";
      more.textContent = `${found.length - CAP} more. Search to find them.`;
      rows.push(more);
    }
    box.replaceChildren(all, ...rows);
    ready();
  };
  const okBtn = $("[data-testid=pivot-menu-ok]");
  const ready = () => (okBtn.disabled = shown.size === 0);
  const load = async () => {
    err.textContent = "";
    items = (await query(el, { tool: "pivot-items", pivot, field: at })).items;
    shown = new Set(items.filter((i) => i.shown).map((i) => i.code));
    for (const b of dlg.querySelectorAll("[data-sort]")) b.setAttribute("aria-pressed", String(info.fields[at].sort === b.dataset.sort));
    draw();
  };
  let busy = false;
  const run = async (more) => {
    if (busy) return;
    busy = true;
    try {
      if (await change(el, { ...spec, ...more })) dlg.close();
    } catch (e) {
      say(e);
    } finally {
      busy = false;
    }
  };
  for (const b of dlg.querySelectorAll("[data-sort]")) b.addEventListener("click", () => run({ sort: { [key()]: b.dataset.sort } }));
  $("select").addEventListener("change", (e) => {
    at = Number(e.target.value);
    search.value = "";
    load().catch(say);
  });
  search.addEventListener("input", draw);
  const apply = () => {
    // As in Excel, a search and OK show what was found and ticked, and nothing else.
    const want = search.value.trim().toLowerCase();
    const keep = want ? items.filter((i) => i.text.toLowerCase().includes(want) && shown.has(i.code)) : items.filter((i) => shown.has(i.code));
    if (!keep.length) return void (err.textContent = "Tick at least one item.");
    const codes = new Set(keep.map((i) => i.code));
    return run({ hide: { [key()]: items.filter((i) => !codes.has(i.code)).map((i) => i.code) } });
  };
  okBtn.addEventListener("click", apply);
  $("[data-testid=pivot-menu-cancel]").addEventListener("click", () => dlg.close());
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement) && !(e.target instanceof HTMLSelectElement)) {
      e.preventDefault();
      if (!okBtn.disabled) void apply();
    }
  });
  await load().catch(say);
  search.focus();
  await done;
}

// ---- a value's settings ----

export const FUNCTIONS = [
  ["sum", "Sum"],
  ["count", "Count"],
  ["average", "Average"],
  ["max", "Max"],
  ["min", "Min"],
  ["product", "Product"],
  ["countNums", "Count Numbers"],
  ["stdDev", "StdDev"],
  ["stdDevp", "StdDevp"],
  ["var", "Var"],
  ["varp", "Varp"],
];
const SHOW_AS = [
  ["normal", "No calculation"],
  ["percentOfTotal", "% of Grand Total"],
  ["percentOfCol", "% of Column Total"],
  ["percentOfRow", "% of Row Total"],
  ["percent", "% Of", 2],
  ["difference", "Difference From", 2],
  ["percentDiff", "% Difference From", 2],
  ["runTotal", "Running Total In", 1],
];
/** How much of a base each way to show a value has: 1 a field, 2 a field and an item of it. */
const baseOf = (show) => (SHOW_AS.find(([f]) => f === show) || [])[2] || 0;
const isShare = (show) => /^percent/.test(show);
const FORMATS = [
  ["General", "General"],
  ["#,##0", "1,234"],
  ["#,##0.00", "1,234.50"],
  ["$#,##0", "$1,234"],
  ["$#,##0.00", "$1,234.50"],
  ["0%", "12%"],
  ["0.00%", "12.35%"],
];

/** Value Field Settings: the name, the function and the number format of one value. Resolves to the changed value, or null. */
export async function valueSettings(el, info, index) {
  const v = info.values[index];
  const calculated = info.fields[v.field].formula != null;
  // The values are compared along a field of the report; the innermost row field first, as in Excel.
  const bases = [...new Set([...(v.base == null ? [] : [v.base]), ...[...info.rows].reverse(), ...[...info.columns].reverse()])];
  const own = FORMATS.some(([f]) => f === v.numberFormat);
  const { dlg, done } = openDialog(el, {
    testid: "pivot-value-settings",
    title: "Value Field Settings",
    html: `<p style="margin:0 0 8px">Source name: ${esc(info.fields[v.field].name)}</p>
<label style="margin-bottom:8px">Custom name<input type="text" autocomplete="off" data-testid="pivot-value-name"></label>
<label style="margin-bottom:8px">Summarize values by<select data-testid="pivot-value-function"${calculated ? ' disabled title="A calculated field is always worked out from sums"' : ""}>${FUNCTIONS.map(([f, l]) => `<option value="${f}"${f === v.function ? " selected" : ""}>${l}</option>`).join("")}</select></label>
<label style="margin-bottom:8px">Show values as<select data-testid="pivot-value-show-as">${SHOW_AS.map(([f, l]) => `<option value="${f}"${f === (v.showAs || "normal") ? " selected" : ""}>${l}</option>`).join("")}</select></label>
<div data-base hidden style="display:grid;grid-template-columns:1fr 1fr;gap:8px;margin-bottom:8px"><label>Base field<select data-testid="pivot-value-base">${bases.map((f) => `<option value="${f}">${esc(info.fields[f].name)}</option>`).join("")}</select></label>
<label data-base-item>Base item<select data-testid="pivot-value-base-item"></select></label></div>
<label>Number format<select data-testid="pivot-value-format">${own ? "" : `<option value="${esc(v.numberFormat)}" selected>${esc(v.numberFormat)}</option>`}${FORMATS.map(([f, l]) => `<option value="${esc(f)}"${f === v.numberFormat ? " selected" : ""}>${l}</option>`).join("")}</select></label>
<p class="err" role="alert" data-testid="pivot-value-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="pivot-value-ok">OK</button><button type="button" data-testid="pivot-value-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(340px,calc(100vw - 24px))";
  const $ = (id) => dlg.querySelector(`[data-testid=pivot-value-${id}]`);
  $("name").value = v.name;
  let named = false;
  $("name").addEventListener("input", () => (named = true));
  let out = null;
  /** The items the values can be compared with: the one before or after, or one by name. */
  const fillItems = async () => {
    const field = Number($("base").value);
    const { items } = await query(el, { tool: "pivot-items", pivot: info.name, field });
    const keep = field === v.base && v.baseItem ? v.baseItem : "previous";
    if (Number($("base").value) !== field) return;
    $("base-item").innerHTML = [["previous", "(previous)"], ["next", "(next)"], ...items.map((i) => [i.code, i.text])].map(([c, t]) => `<option value="${esc(c)}"${c === keep ? " selected" : ""}>${esc(t)}</option>`).join("");
  };
  const fail = (e) => ($("error").textContent = cleanMessage(e));
  const showBase = () => {
    const needs = baseOf($("show-as").value);
    dlg.querySelector("[data-base]").hidden = !needs;
    dlg.querySelector("[data-base-item]").hidden = needs < 2;
    $("error").textContent = needs && !bases.length ? "Put a field in Rows or Columns first. The values are compared along it." : "";
    $("ok").disabled = needs > 0 && !bases.length;
  };
  $("base").addEventListener("change", () => void fillItems().catch(fail));
  showBase();
  if (bases.length) void fillItems().catch(fail);
  // A share is a percentage; the box shows the format it will have.
  const percent = () => $("format").value.endsWith("%");
  $("show-as").addEventListener("change", () => {
    showBase();
    const share = isShare($("show-as").value);
    if (share !== percent()) $("format").value = share ? "0.00%" : own ? v.numberFormat.endsWith("%") ? "General" : v.numberFormat : v.numberFormat;
  });
  const ok = () => {
    const fn = $("function").value;
    out = { field: v.field, function: fn, showAs: $("show-as").value, numberFormat: $("format").value };
    if (baseOf(out.showAs)) out.base = Number($("base").value);
    if (baseOf(out.showAs) > 1) out.baseItem = $("base-item").value || "previous";
    // Another function renames "Sum of Sales" by itself; a name of the person's own stays.
    const plain = new RegExp(`^(${FUNCTIONS.map(([, l]) => l).join("|")}) of `).test(v.name);
    if (named || (fn === v.function) || !plain) out.name = $("name").value.trim() || undefined;
    dlg.close();
  };
  $("ok").addEventListener("click", ok);
  $("cancel").addEventListener("click", () => dlg.close());
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      if (!$("ok").disabled) ok();
    }
  });
  $("name").select();
  await done;
  return out;
}

// ---- dates and numbers in groups ----

const UNITS = [["days", "Days"], ["months", "Months"], ["quarters", "Quarters"], ["years", "Years"]];

const isGrouped = (field) => field.group.length > 0 || !!field.steps;

/** Grouping of a column of numbers: where the groups start and end, and how wide each one is. */
async function groupNumbers(el, spec, field) {
  const now = field.steps || field.numbers;
  const box = (id, label, value, own) => `<label style="display:grid;grid-template-columns:auto 1fr 90px;align-items:center;gap:6px;margin-bottom:6px"><input type="checkbox" aria-label="${label}: from the data"${own ? "" : " checked"} data-testid="pivot-group-auto-${id}"><span>${label}</span><input type="text" inputmode="decimal" autocomplete="off" aria-label="${label}" value="${value}" data-testid="pivot-group-${id}"></label>`;
  const { dlg, done } = openDialog(el, {
    testid: "pivot-group",
    title: "Grouping",
    html: `<p style="margin:0 0 8px">Group ${esc(field.name)}. A tick keeps an end at the data's own.</p>
${box("start", "Starting at", now.start, now.ownStart)}${box("end", "Ending at", now.end, now.ownEnd)}
<label style="display:grid;grid-template-columns:1fr 90px;align-items:center;gap:6px">By<input type="text" inputmode="decimal" autocomplete="off" value="${now.by}" data-testid="pivot-group-by"></label>
<p class="err" role="alert" data-testid="pivot-group-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="pivot-group-ok">OK</button><button type="button" data-testid="pivot-group-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(300px,calc(100vw - 24px))";
  const $ = (id) => dlg.querySelector(`[data-testid=pivot-group-${id}]`);
  for (const id of ["start", "end"]) {
    // Typing an end sets it; the tick gives it back to the data.
    $(id).addEventListener("input", () => ($(`auto-${id}`).checked = false));
    $(`auto-${id}`).addEventListener("change", (e) => {
      if (e.target.checked) $(id).value = (field.numbers || now)[id];
    });
  }
  const number = (id) => {
    const text = $(id).value.trim();
    const n = Number(text.replace(/,/g, ""));
    if (!text || !Number.isFinite(n)) {
      $(id).focus();
      throw new Error("Type a number, for example 10.");
    }
    return n;
  };
  let busy = false;
  const ok = async () => {
    if (busy) return;
    busy = true;
    $("error").textContent = "";
    try {
      const steps = { by: number("by") };
      for (const id of ["start", "end"]) if (!$(`auto-${id}`).checked) steps[id] = number(id);
      if (await change(el, { ...spec, group: { [field.name]: steps } })) dlg.close();
    } catch (e) {
      $("error").textContent = cleanMessage(e);
    } finally {
      busy = false;
    }
  };
  $("ok").addEventListener("click", ok);
  $("cancel").addEventListener("click", () => dlg.close());
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      void ok();
    }
  });
  $("by").select();
  await done;
}

/** Grouping: which units the dates of the field `f` (or of the column it was made from) are shown by, or its numbers in steps. */
export async function groupField(el, spec, info, f) {
  const field = info.fields[info.fields[f].groupOf ?? f];
  if (!field.canGroup) return alertBox(el, TITLE, "Cannot group that selection. A column can be grouped when it holds only dates or only numbers.");
  if (field.steps || field.numbers) return groupNumbers(el, spec, field);
  const on = field.group.length ? field.group : field.dates.length ? field.dates : ["months"];
  const { dlg, done } = openDialog(el, {
    testid: "pivot-group",
    title: "Grouping",
    html: `<p style="margin:0 0 8px">Show ${esc(field.name)} by</p>
<div role="group" aria-label="By">${UNITS.map(([u, l]) => `<label style="display:flex;align-items:center;gap:6px;padding:2px 0"><input type="checkbox" value="${u}"${on.includes(u) ? " checked" : ""} data-testid="pivot-group-${u}">${l}</label>`).join("")}</div>
<p class="err" role="alert" data-testid="pivot-group-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="pivot-group-ok">OK</button><button type="button" data-testid="pivot-group-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(280px,calc(100vw - 24px))";
  const err = dlg.querySelector(".err");
  let busy = false;
  const ok = async () => {
    const units = [...dlg.querySelectorAll("input:checked")].map((i) => i.value);
    if (!units.length) return void (err.textContent = "Tick at least one unit.");
    if (busy) return;
    busy = true;
    try {
      if (await change(el, { ...spec, group: { [field.name]: units } })) dlg.close();
    } catch (e) {
      err.textContent = cleanMessage(e);
    } finally {
      busy = false;
    }
  };
  dlg.querySelector(".ok").addEventListener("click", ok);
  dlg.querySelector("[data-testid=pivot-group-cancel]").addEventListener("click", () => dlg.close());
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      void ok();
    }
  });
  dlg.querySelector("input").focus();
  await done;
}

// ---- calculated fields ----

/** Calculated Field: a formula over the report's fields, made, changed or deleted. `field`: the one to show first. */
export async function calculatedField(el, spec, info, field) {
  const own = info.fields.filter((f) => f.formula != null);
  const { dlg, done } = openDialog(el, {
    testid: "pivot-calc",
    title: "Calculated Field",
    html: `<label style="margin-bottom:8px"${own.length ? "" : " hidden"}>Field to change<select data-testid="pivot-calc-pick"><option value="">New field</option>${own.map((f) => `<option>${esc(f.name)}</option>`).join("")}</select></label>
<label style="margin-bottom:8px">Name<input type="text" autocomplete="off" maxlength="255" data-testid="pivot-calc-name"></label>
<label style="margin-bottom:8px">Formula<input type="text" autocomplete="off" spellcheck="false" data-testid="pivot-calc-formula"></label>
<label>Fields<select size="6" style="height:auto" data-testid="pivot-calc-fields"></select></label>
<div class="bar" style="margin:6px 0 0"><button type="button" data-testid="pivot-calc-insert">Insert Field</button></div>
<p class="err" role="alert" data-testid="pivot-calc-error"></p>
<div class="foot"><button type="button" data-testid="pivot-calc-delete" style="margin-right:auto">Delete</button><button type="button" class="ok" data-testid="pivot-calc-ok">Add</button><button type="button" data-testid="pivot-calc-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(380px,calc(100vw - 24px))";
  const $ = (id) => dlg.querySelector(`[data-testid=pivot-calc-${id}]`);
  const [pick, name, formula, list] = [$("pick"), $("name"), $("formula"), $("fields")];
  const freeName = () => {
    for (let n = 1; ; n++) if (!info.fields.some((f) => f.name.toLowerCase() === `field${n}`)) return `Field${n}`;
  };
  const load = () => {
    const f = own.find((o) => o.name === pick.value);
    name.value = f ? f.name : freeName();
    formula.value = f ? `=${f.formula}` : "=";
    // A field can't be part of its own formula, and a group of dates has no number to add up.
    const usable = info.fields.filter((o) => o !== f && o.groupOf == null);
    list.replaceChildren(...usable.map((o) => Object.assign(document.createElement("option"), { value: o.inFormula, textContent: o.name })));
    list.selectedIndex = 0;
    $("delete").hidden = !f;
    $("ok").textContent = f ? "Change" : "Add";
    $("error").textContent = "";
  };
  pick.value = own.some((f) => f.name === field) ? field : "";
  load();
  pick.addEventListener("change", load);
  const insertField = () => {
    if (!list.value) return;
    const [a, b] = [formula.selectionStart, formula.selectionEnd];
    formula.setRangeText(list.value, a, b, "end");
    formula.focus();
  };
  $("insert").addEventListener("mousedown", (e) => e.preventDefault());
  $("insert").addEventListener("click", insertField);
  list.addEventListener("dblclick", insertField);
  let busy = false;
  const send = async (calculated) => {
    if (busy) return;
    busy = true;
    $("error").textContent = "";
    try {
      if (await change(el, { ...spec, calculated })) dlg.close();
    } catch (e) {
      $("error").textContent = cleanMessage(e);
      formula.focus();
    } finally {
      busy = false;
    }
  };
  const ok = () => {
    const was = pick.value;
    const now = name.value.trim();
    if (!now) {
      $("error").textContent = "Type a name for the field.";
      return name.focus();
    }
    // A new one never writes over one that is there: its name is taken.
    if (!was && own.some((f) => f.name.toLowerCase() === now.toLowerCase())) {
      $("error").textContent = "PivotTable field name already exists.";
      return name.focus();
    }
    void send({ [was || now]: { name: now, formula: formula.value } });
  };
  $("ok").addEventListener("click", ok);
  $("delete").addEventListener("click", () => void send({ [pick.value]: null }));
  $("cancel").addEventListener("click", () => dlg.close());
  dlg.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || e.target instanceof HTMLButtonElement) return;
    e.preventDefault();
    e.target === list ? insertField() : ok();
  });
  if (pick.value) formula.focus();
  else name.select();
  await done;
}

// ---- the PivotTable tabs ----

/** `pivot.<id>=<value>` as what `setPivotTable` takes; null for an unknown one. */
export function optionOf(id, value, state) {
  const flag = (key) => ({ [key]: value ? value === "on" : !state[key] });
  switch (id) {
    case "layout":
      return ["compact", "outline", "tabular"].includes(value) ? { layout: value } : null;
    case "subtotals":
      return flag("subtotals");
    case "grand-totals":
      // "Rows" are the totals at the end of each row, which stand in a column of their own.
      return { both: { grandTotalRow: true, grandTotalColumn: true }, rows: { grandTotalRow: false, grandTotalColumn: true }, columns: { grandTotalRow: true, grandTotalColumn: false }, off: { grandTotalRow: false, grandTotalColumn: false } }[value] || null;
    case "style":
      return value ? { style: value === "none" ? null : value } : null;
    case "row-headers":
      return flag("rowHeaders");
    case "column-headers":
      return flag("columnHeaders");
    case "banded-rows":
      return flag("bandedRows");
    case "banded-columns":
      return flag("bandedColumns");
    default:
      return null;
  }
}

/** The field and the item under the active cell, for Expand and Collapse. */
async function activeField(el) {
  const at = await query(el, { tool: "selection" });
  const cell = await query(el, { tool: "pivot-cell", row: at.row, col: at.col });
  return { at, cell };
}

async function fold(el, spec, collapsed) {
  const info = await query(el, { tool: "pivot" });
  const { cell } = await activeField(el);
  // Outside the row labels it is the outermost field, the one that folds the report up most.
  let field = cell.area === "item" || cell.area === "rows" ? cell.field : info.rows?.[0];
  if (field === info.rows?.[info.rows.length - 1]) field = info.rows[Math.max(0, info.rows.length - 2)];
  if (field == null || (info.rows || []).length < 2) return alertBox(el, TITLE, "Put a second field under Rows first. Its items then fold under the first one's.");
  return tell(el, { ...spec, collapse: { field, collapsed } });
}

/** One of `insert.pivot-table`, `data.refresh-all` and `pivot.*`. */
export async function run(el, arg) {
  if (el._nxGridSel) await el._nxGridSel.settled();
  if (arg === "insert.pivot-table") return insert(el);
  const [id, value] = arg.includes("=") ? [arg.slice(0, arg.indexOf("=")), arg.slice(arg.indexOf("=") + 1)] : [arg, ""];
  const at = await query(el, { tool: "selection" });
  if (id === "data.refresh-all") return tell(el, { command: "refreshPivotTables", sheet: at.sheet, all: true });
  let state;
  try {
    state = await query(el, { tool: "pivot" });
  } catch (e) {
    return alertBox(el, TITLE, cleanMessage(e));
  }
  if (id === "pivot.field-list") return void el.dispatchEvent(new CustomEvent("nitro-pivot-fields"));
  if (state.blocked) return alertBox(el, TITLE, state.blocked);
  const spec = { command: "setPivotTable", sheet: at.sheet, pivot: state.name };
  switch (id) {
    case "pivot.refresh":
      return tell(el, { ...spec, command: "refreshPivotTables" });
    case "pivot.change-source":
      return changeSource(el, spec);
    case "pivot.expand":
      return fold(el, spec, false);
    case "pivot.collapse":
      return fold(el, spec, true);
    case "pivot.group":
    case "pivot.ungroup": {
      // The field under the active cell, else the first column of dates or numbers in the report.
      const { cell } = await activeField(el);
      const base = (f) => state.fields[f]?.groupOf ?? f;
      const used = [cell.field, ...state.rows, ...state.columns, ...state.filters].filter((f) => f != null).map(base);
      const f = used.find((i) => state.fields[i].canGroup);
      if (f === undefined) return alertBox(el, TITLE, "Cannot group that selection. Put a column of dates or numbers in Rows or Columns first.");
      if (id === "pivot.group") return groupField(el, spec, state, f);
      return isGrouped(state.fields[f]) ? tell(el, { ...spec, group: { [state.fields[f].name]: [] } }) : undefined;
    }
    case "pivot.calculated-field":
      return calculatedField(el, spec, state);
    case "pivot.clear":
      return tell(el, { ...spec, rows: [], columns: [], filters: [], values: [] });
    case "pivot.remove":
      return tell(el, { ...spec, command: "removePivotTable" });
    default: {
      const more = optionOf(id.slice("pivot.".length), value, state);
      if (!more) return alertBox(el, TITLE, `${arg} is not a PivotTable command.`);
      return tell(el, { ...spec, ...more });
    }
  }
}

/** A press on a decoration of a report: its fold box folds that item, its button opens the field's menu. */
export async function press(el, node) {
  const m = /^pivot-(drill|field-button)-(\d+)-(\d+)$/.exec(node.dataset.testid || "");
  if (!m) return;
  const [row, col] = [Number(m[2]), Number(m[3])];
  const anchor = node.getBoundingClientRect();
  const cell = await query(el, { tool: "pivot-cell", row, col });
  if (cell.field == null) return;
  const { sheet } = cell;
  const info = await query(el, { tool: "pivot", row, col });
  if (m[1] === "drill") return tell(el, { command: "setPivotTable", sheet, pivot: info.name, collapse: { field: cell.field, item: cell.item, collapsed: !cell.collapsed } });
  await fieldMenu(el, { pivot: info.name, sheet, fields: cell.fields || [cell.field], field: cell.field, anchor });
}

/** A double-click on a number of a report: the rows behind it, on a sheet of their own. False on any other cell. */
export async function details(el) {
  const at = await query(el, { tool: "selection" });
  const cell = await query(el, { tool: "pivot-cell", row: at.row, col: at.col });
  if (!cell.number) return false;
  await tell(el, { command: "showPivotDetails", sheet: cell.sheet ?? at.sheet, row: at.row, col: at.col });
  return true;
}

/** Alt+Down on a cell with a field button: the same menu. True when there was one. */
export async function openAtActive(el) {
  const at = await query(el, { tool: "selection" });
  const node = el.shadowRoot.querySelector(`[data-testid="pivot-field-button-${at.row}-${at.col}"]`);
  if (!node) return false;
  await press(el, node);
  return true;
}
