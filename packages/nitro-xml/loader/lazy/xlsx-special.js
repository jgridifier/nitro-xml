// SPDX-License-Identifier: MIT
// Excel's Go To Special (#1126), lazy: off the eager budget. The engine owns every rule (`host-goto-special` picks
// the cells, coalesces them into rectangles, refuses more areas than a selection can carry and selects them with the
// first match active). This file draws the dialog (reached from Go To's "Special…" and Home > Find & Select) and
// is the host API, `el.goToSpecial`.
import { hostAction } from "./autofilter.js";
import { applyChromePatch } from "./chrome-patch.js";
import { cleanMessage, openDialog } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const STYLE = `
.xg-gs{width:min(440px,calc(100vw - 24px))}
.xg-gs .types{display:grid;grid-template-columns:1fr 1fr;gap:0 12px}
.xg-gs .opt{border:0;padding:0;margin:0 0 0 22px;display:flex;gap:12px}
.xg-gs .opt:disabled,.xg-gs .opt:disabled label{color:var(--mut,var(--nx-ink-muted,#605e5c))}
.xg-gs fieldset{margin:0 0 8px;padding:6px 10px 8px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px))}
.xg-gs legend{padding:0 4px}
.xg-gs label{display:flex;align-items:center;gap:6px;padding:1px 0}
.xg-gs .vals{display:grid;grid-template-columns:1fr 1fr;gap:0 12px;margin-left:22px}
.xg-gs .vals:disabled,.xg-gs .vals:disabled label{color:var(--mut,var(--nx-ink-muted,#605e5c))}
.xg-gs :is(input[type=radio],input[type=checkbox]):focus-visible{outline:2px solid var(--acc,var(--nx-accent,#107c41));outline-offset:1px}
`;

const coded = (code, message) => Object.assign(new Error(message), { code });

// Excel's order. Objects is not offered: a drawing is not a member of the cell selection this engine keeps, so there is
// nothing for it to select.
const TYPES = [
  ["notes", "Notes"],
  ["constants", "Constants"],
  ["formulas", "Formulas"],
  ["blanks", "Blanks"],
  ["currentRegion", "Current region"],
  ["currentArray", "Current array"],
  ["rowDifferences", "Row differences"],
  ["columnDifferences", "Column differences"],
  ["precedents", "Precedents"],
  ["dependents", "Dependents"],
  ["lastCell", "Last cell"],
  ["visibleCells", "Visible cells only"],
  ["conditionalFormats", "Conditional formats"],
  ["dataValidation", "Data validation"],
];
// The sub-option of a type: the value types of Constants and Formulas, All or Same of formats and validation, Direct only
// or All levels of Precedents and Dependents.
const WHICH = [["all", "All"], ["same", "Same"]];
const LEVELS = [["direct", "Direct only"], ["all", "All levels"]];
const TAKES_WHICH = new Set(["conditionalFormats", "dataValidation"]);
const TAKES_LEVELS = new Set(["precedents", "dependents"]);
const VALUES = [
  ["numbers", "Numbers"],
  ["text", "Text"],
  ["logicals", "Logicals"],
  ["errors", "Errors"],
];
const TAKES_VALUES = new Set(["constants", "formulas"]);

/** The argument the engine takes, refusing what it would not: an unknown type, stray fields, a flag that is not a boolean. */
function checked(spec) {
  if (!spec || typeof spec !== "object" || Array.isArray(spec)) throw coded("bad_argument", "goToSpecial needs an object: { type, values? }");
  const extra = Object.keys(spec).find((k) => !["type", "values", "which", "levels"].includes(k));
  if (extra) throw coded("bad_argument", `goToSpecial: unknown field \`${extra}\``);
  if (!TYPES.some(([t]) => t === spec.type)) {
    throw coded("bad_argument", `goToSpecial: unknown type ${JSON.stringify(spec.type)}; use one of ${TYPES.map(([t]) => t).join(", ")}`);
  }
  const out = { type: spec.type };
  for (const [field, takes, choices] of [["which", TAKES_WHICH, WHICH], ["levels", TAKES_LEVELS, LEVELS]]) {
    if (spec[field] === undefined) continue;
    if (!takes.has(spec.type)) throw coded("bad_argument", `goToSpecial: \`${field}\` does not apply to ${spec.type}`);
    if (!choices.some(([c]) => c === spec[field])) {
      throw coded("bad_argument", `goToSpecial: \`${field}\` must be ${choices.map(([c]) => JSON.stringify(c)).join(" or ")}`);
    }
    out[field] = spec[field];
  }
  if (spec.values !== undefined) {
    if (!TAKES_VALUES.has(spec.type)) throw coded("bad_argument", `goToSpecial: \`values\` is only for constants and formulas, not ${spec.type}`);
    const v = spec.values;
    if (!v || typeof v !== "object" || Array.isArray(v)) throw coded("bad_argument", "goToSpecial: `values` must be an object");
    for (const [k, on] of Object.entries(v)) {
      if (!VALUES.some(([n]) => n === k)) throw coded("bad_argument", `goToSpecial: unknown value type \`${k}\``);
      if (typeof on !== "boolean") throw coded("bad_argument", `goToSpecial: \`values.${k}\` must be true or false`);
    }
    out.values = { ...v };
  }
  return out;
}

/**
 * Select the cells of one kind as a multi-range selection (first match active) and resolve to the selected ranges as
 * A1 strings. Within the selection when it is more than one cell, else within the sheet's used range. Rejects
 * `no_cells` ("No cells were found.", selection unchanged), `too_many_areas`, or `bad_argument`.
 */
export async function goToSpecial(el, spec) {
  if (!el.document) throw coded("no_document", "no document");
  const arg = checked(spec);
  const grid = el._nxGridSel;
  if (grid) await grid.settled();
  const res = await hostAction(el, "host-goto-special", JSON.stringify(arg));
  if (res.action !== "goto" || !Array.isArray(res.ranges)) throw coded("goto_failed", "the engine did not move the selection");
  if ((res.h != null || res.hf != null) && el._ch) applyChromePatch(el._ch, res);
  if (grid) await grid.afterGoto(res);
  return res.ranges;
}

/** Go To Special without the dialog, for Find & Select's entries: a refusal is Excel's message box, not an exception. */
export async function runSpecial(el, spec) {
  try {
    await goToSpecial(el, spec);
  } catch (e) {
    await alertBox(el, "Go To Special", cleanMessage(e));
  }
}

/** The dialog. Resolves when it closes. */
export async function openSpecial(el) {
  const sr = el.shadowRoot;
  if (!sr.querySelector("style[data-xg-gs]")) {
    const st = document.createElement("style");
    st.dataset.xgGs = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
  const last = el._nxGoToSpecialLastChoice || { type: "constants", values: {} };
  const radios = TYPES.map(([t, label]) => `<label><input type="radio" name="gs-type" value="${t}" data-testid="gs-${t}"${t === last.type ? " checked" : ""}>${label}</label>`).join("");
  const boxes = VALUES.map(([k, label]) => `<label><input type="checkbox" value="${k}" data-testid="gs-${k}"${last.values[k] === false ? "" : " checked"}>${label}</label>`).join("");
  const sub = (name, list, picked) =>
    list.map(([v, label]) => `<label><input type="radio" name="gs-${name}" value="${v}" data-testid="gs-${name}-${v}"${v === picked ? " checked" : ""}>${label}</label>`).join("");
  const { dlg, done } = openDialog(el, {
    testid: "goto-special-dialog",
    title: "Go To Special",
    html: `<fieldset><legend>Select</legend><div class="types">${radios}</div>
<fieldset class="vals" aria-label="Value types" data-testid="gs-values" style="border:0;padding:0">${boxes}</fieldset>
<fieldset class="opt" aria-label="Formats and validation" data-testid="gs-which">${sub("which", WHICH, last.which || "all")}</fieldset>
<fieldset class="opt" aria-label="Precedents and dependents" data-testid="gs-levels">${sub("levels", LEVELS, last.levels || "direct")}</fieldset></fieldset>
<p class="err" role="alert" data-testid="gs-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="gs-ok">OK</button><button type="button" data-testid="gs-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-gs");
  // The sheet's key handling (arrows move the selection) leaves what is marked as its own UI alone: the radio group needs its arrows.
  dlg.dataset.nxUi = "";
  const group = dlg.querySelector(".vals");
  const picked = () => dlg.querySelector("input[name=gs-type]:checked").value;
  const whichGroup = dlg.querySelector("[data-testid=gs-which]");
  const levelsGroup = dlg.querySelector("[data-testid=gs-levels]");
  const sync = () => {
    group.disabled = !TAKES_VALUES.has(picked());
    whichGroup.disabled = !TAKES_WHICH.has(picked());
    levelsGroup.disabled = !TAKES_LEVELS.has(picked());
  };
  dlg.querySelectorAll("input[name=gs-type]").forEach((r) => r.addEventListener("change", sync));
  sync();
  let outcome = null;
  dlg.querySelector("[data-testid=gs-cancel]").addEventListener("click", () => dlg.close());
  dlg.querySelector(".ok").addEventListener("click", async () => {
    const type = picked();
    const spec = { type };
    if (TAKES_VALUES.has(type)) {
      spec.values = {};
      dlg.querySelectorAll(".vals input").forEach((b) => (spec.values[b.value] = b.checked));
      if (!Object.values(spec.values).some(Boolean)) {
        dlg.querySelector("[data-testid=gs-error]").textContent = "Choose at least one of Numbers, Text, Logicals and Errors.";
        return;
      }
    }
    const choice = (name) => dlg.querySelector(`input[name=gs-${name}]:checked`).value;
    if (TAKES_WHICH.has(type)) spec.which = choice("which");
    if (TAKES_LEVELS.has(type)) spec.levels = choice("levels");
    el._nxGoToSpecialLastChoice = { type, values: spec.values || last.values, which: spec.which || last.which, levels: spec.levels || last.levels };
    try {
      await goToSpecial(el, spec);
    } catch (e) {
      // Excel says so in a message box and leaves the selection where it was.
      outcome = e;
    }
    dlg.close();
  });
  // Enter takes the dialog's default action wherever focus is, except on a button (which does its own).
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      dlg.querySelector(".ok").click();
    }
  });
  dlg.querySelector("input[name=gs-type]:checked").focus();
  await done;
  if (outcome) await alertBox(el, "Go To Special", cleanMessage(outcome));
}
