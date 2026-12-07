// SPDX-License-Identifier: MIT
/**
 * Data > Data Validation… (#606): Excel's Data Validation dialog. Settings (Allow, Data, the value fields, Ignore blank,
 * In-cell dropdown, "apply to all other cells with the same settings"), Input Message and Error Alert tabs, Clear All.
 * Nothing reaches the sheet until OK; OK is one undo step. The engine refuses what Excel refuses (a minimum above the
 * maximum, a typed list over 255 characters, a bad formula) and the dialog shows its words and stays open.
 * Lazy: loaded with the first open.
 */
import { hostAction } from "./autofilter.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";

const STYLE = `
.xg-dv{width:min(520px,calc(100vw - 24px))}
.xg-dv [role=tablist]{display:flex;gap:2px;border-bottom:1px solid var(--bd,var(--nx-border,#c8c6c4));margin:0 0 10px}
.xg-dv [role=tab]{height:30px;padding:0 14px;border:1px solid transparent;border-bottom:0;border-radius:var(--r,var(--nx-radius,4px)) var(--r,var(--nx-radius,4px)) 0 0;background:transparent}
.xg-dv [role=tab][aria-selected=true]{background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border-color:var(--bd,var(--nx-border,#c8c6c4));font-weight:600;margin-bottom:-1px;border-bottom:1px solid var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)))}
.xg-dv [role=tabpanel]{display:grid;gap:10px;min-height:210px;align-content:start}
.xg-dv .row{display:grid;gap:4px}
.xg-dv .chk{display:flex;align-items:center;gap:6px}
.xg-dv textarea{min-height:84px;resize:vertical}
.xg-dv .foot{justify-content:space-between}
.xg-dv .foot .r{display:flex;gap:6px}
.xg-dv .hint{margin:0;color:var(--mut,var(--nx-ink-muted,#605e5c));font-size:11px}
`;

const ALLOW = [
  ["any", "Any value"],
  ["whole", "Whole number"],
  ["decimal", "Decimal"],
  ["list", "List"],
  ["date", "Date"],
  ["time", "Time"],
  ["textLength", "Text length"],
  ["custom", "Custom"],
];
const OPS = [
  ["between", "between"],
  ["notBetween", "not between"],
  ["equal", "equal to"],
  ["notEqual", "not equal to"],
  ["greaterThan", "greater than"],
  ["lessThan", "less than"],
  ["greaterThanOrEqual", "greater than or equal to"],
  ["lessThanOrEqual", "less than or equal to"],
];
const NOUN = { whole: ["Minimum", "Maximum", "Value"], decimal: ["Minimum", "Maximum", "Value"], textLength: ["Minimum", "Maximum", "Length"], date: ["Start date", "End date", "Date"], time: ["Start time", "End time", "Time"] };
const HINT = { date: "A date as yyyy-mm-dd, a cell reference or a formula.", time: "A time as hh:mm, a cell reference or a formula." };
const asJson = (r) => (typeof r === "string" ? JSON.parse(r) : r);
const opts = (list, on) => list.map(([v, t]) => `<option value="${v}"${v === on ? " selected" : ""}>${t}</option>`).join("");

/** A list rule's formula as the Source box shows it: typed items as `a,b,c`, anything else as `=ref`. */
const sourceText = (f) => (f && f.startsWith('"') ? f.slice(1, f.endsWith('"') && f.length > 1 ? -1 : undefined).replace(/""/g, '"') : f ? "=" + f : "");
/** The Source box as the engine's formula: `=ref` loses its sign, typed items are quoted. */
const sourceFormula = (t) => (t.startsWith("=") ? t.slice(1) : '"' + t.replace(/"/g, '""') + '"');

/** Open the dialog for the selection. Resolves when it closes. */
export async function open(el) {
  const got = asJson(await hostAction(el, "host-dv-get", ""));
  const sheet = got.sheet;
  const rule = got.rule;
  const sr = el.shadowRoot;
  if (!sr.querySelector("style[data-xg-dv]")) {
    const st = document.createElement("style");
    st.dataset.xgDv = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
  const { dlg, done } = openDialog(el, {
    testid: "dv-dialog",
    title: "Data Validation",
    html: `
    <div role="tablist" aria-label="Data validation settings">
      <button type="button" role="tab" id="dv-t0" aria-controls="dv-p0" aria-selected="true" data-testid="dv-tab-settings">Settings</button>
      <button type="button" role="tab" id="dv-t1" aria-controls="dv-p1" aria-selected="false" tabindex="-1" data-testid="dv-tab-input">Input Message</button>
      <button type="button" role="tab" id="dv-t2" aria-controls="dv-p2" aria-selected="false" tabindex="-1" data-testid="dv-tab-error">Error Alert</button>
    </div>
    <div role="tabpanel" id="dv-p0" aria-labelledby="dv-t0">
      <div class="row"><label for="dv-allow">Allow:</label><select id="dv-allow" data-testid="dv-allow">${opts(ALLOW, "any")}</select></div>
      <div class="row" data-r="op"><label for="dv-op">Data:</label><select id="dv-op" data-testid="dv-operator">${opts(OPS, "between")}</select></div>
      <div class="row" data-r="f1"><label for="dv-f1" data-l="f1">Minimum:</label><input id="dv-f1" data-testid="dv-f1" autocomplete="off"></div>
      <div class="row" data-r="f2"><label for="dv-f2" data-l="f2">Maximum:</label><input id="dv-f2" data-testid="dv-f2" autocomplete="off"></div>
      <p class="hint" data-r="hint" data-testid="dv-hint"></p>
      <label class="chk" data-r="blank"><input type="checkbox" id="dv-blank" data-testid="dv-blank" checked> Ignore blank</label>
      <label class="chk" data-r="arrow"><input type="checkbox" id="dv-arrow" data-testid="dv-dropdown" checked> In-cell dropdown</label>
      <div class="row"><label for="dv-at">Applies to:</label><input id="dv-at" data-testid="dv-applies" autocomplete="off" value="${got.selection}"></div>
      <label class="chk" data-r="all"><input type="checkbox" id="dv-all" data-testid="dv-all"> Apply these changes to all other cells with the same settings</label>
    </div>
    <div role="tabpanel" id="dv-p1" aria-labelledby="dv-t1" hidden>
      <label class="chk"><input type="checkbox" id="dv-im" data-testid="dv-input-show" checked> Show input message when cell is selected</label>
      <div class="row"><label for="dv-it">Title:</label><input id="dv-it" data-testid="dv-input-title" maxlength="32" autocomplete="off"></div>
      <div class="row"><label for="dv-ib">Input message:</label><textarea id="dv-ib" data-testid="dv-input-message" maxlength="255"></textarea></div>
    </div>
    <div role="tabpanel" id="dv-p2" aria-labelledby="dv-t2" hidden>
      <label class="chk"><input type="checkbox" id="dv-em" data-testid="dv-error-show" checked> Show error alert after invalid data is entered</label>
      <div class="row"><label for="dv-es">Style:</label><select id="dv-es" data-testid="dv-error-style"><option value="stop">Stop</option><option value="warning">Warning</option><option value="information">Information</option></select></div>
      <div class="row"><label for="dv-et">Title:</label><input id="dv-et" data-testid="dv-error-title" maxlength="32" autocomplete="off"></div>
      <div class="row"><label for="dv-eb">Error message:</label><textarea id="dv-eb" data-testid="dv-error-message" maxlength="255"></textarea></div>
    </div>
    <p class="err" role="alert" data-testid="dv-error"></p>
    <div class="foot"><button type="button" data-m="clear" data-testid="dv-clear">Clear All</button>
      <div class="r"><button type="button" class="ok" data-m="ok" data-testid="dv-ok">OK</button><button type="button" data-m="cancel" data-testid="dv-cancel">Cancel</button></div></div>`,
  });
  dlg.classList.add("xg-dv");
  const $ = (id) => dlg.querySelector("#" + id);
  const row = (n) => dlg.querySelector(`[data-r=${n}]`);
  const err = dlg.querySelector("[data-testid=dv-error]");
  const tabs = [...dlg.querySelectorAll("[role=tab]")];
  const panels = [...dlg.querySelectorAll("[role=tabpanel]")];

  const showTab = (i, focus) => {
    tabs.forEach((t, k) => {
      t.setAttribute("aria-selected", String(k === i));
      t.tabIndex = k === i ? 0 : -1;
      panels[k].hidden = k !== i;
    });
    if (focus) tabs[i].focus();
  };
  tabs.forEach((t, i) =>
    t.addEventListener("keydown", (e) => {
      const to = e.key === "ArrowRight" ? (i + 1) % 3 : e.key === "ArrowLeft" ? (i + 2) % 3 : e.key === "Home" ? 0 : e.key === "End" ? 2 : -1;
      if (to < 0) return;
      e.preventDefault();
      showTab(to, true);
    }),
  );
  tabs.forEach((t, i) => t.addEventListener("click", () => showTab(i, false)));

  const layout = () => {
    const kind = $("dv-allow").value;
    const op = $("dv-op").value;
    const two = op === "between" || op === "notBetween";
    const plain = kind === "any" || kind === "list" || kind === "custom";
    row("op").hidden = plain;
    row("f1").hidden = kind === "any";
    row("f2").hidden = plain || !two;
    row("blank").hidden = kind === "any";
    row("arrow").hidden = kind !== "list";
    row("hint").hidden = !HINT[kind];
    row("hint").textContent = HINT[kind] || "";
    const [lo, hi, one] = NOUN[kind] || [];
    dlg.querySelector("[data-l=f1]").textContent = kind === "list" ? "Source:" : kind === "custom" ? "Formula:" : (two ? lo : one) + ":";
    dlg.querySelector("[data-l=f2]").textContent = (hi || "Maximum") + ":";
    $("dv-f1").placeholder = kind === "list" ? "Items separated by commas, or =$A$1:$A$5" : "";
  };
  $("dv-allow").addEventListener("change", layout);
  $("dv-op").addEventListener("change", layout);

  const defaults = () => {
    $("dv-allow").value = "any";
    $("dv-op").value = "between";
    for (const id of ["dv-f1", "dv-f2", "dv-it", "dv-ib", "dv-et", "dv-eb"]) $(id).value = "";
    $("dv-blank").checked = true;
    $("dv-arrow").checked = true;
    $("dv-all").checked = false;
    $("dv-im").checked = true;
    $("dv-em").checked = true;
    $("dv-es").value = "stop";
    layout();
  };
  defaults();
  if (rule) {
    $("dv-allow").value = rule.type;
    $("dv-op").value = rule.operator;
    $("dv-f1").value = rule.type === "list" ? sourceText(rule.formula1) : rule.formula1 || "";
    $("dv-f2").value = rule.formula2 || "";
    $("dv-blank").checked = rule.allowBlank;
    $("dv-arrow").checked = rule.inCellDropdown;
    $("dv-im").checked = rule.showInputMessage;
    $("dv-it").value = rule.promptTitle || "";
    $("dv-ib").value = rule.prompt || "";
    $("dv-em").checked = rule.showErrorMessage;
    $("dv-es").value = rule.errorStyle;
    $("dv-et").value = rule.errorTitle || "";
    $("dv-eb").value = rule.error || "";
    layout();
  }
  const all = $("dv-all");
  all.disabled = !rule || !rule.editable;
  if (rule && !rule.editable) err.textContent = "These cells have a validation Excel keeps in an extension (a list from another sheet); it cannot be edited here.";

  const spec = () => {
    const kind = $("dv-allow").value;
    const two = ["between", "notBetween"].includes($("dv-op").value);
    const s = { type: kind, allowBlank: $("dv-blank").checked };
    s.formula1 = kind === "list" ? sourceFormula($("dv-f1").value.trim()) : $("dv-f1").value;
    if (kind !== "list" && kind !== "custom") {
      s.operator = $("dv-op").value;
      if (two) s.formula2 = $("dv-f2").value;
    }
    if (kind === "list") s.inCellDropdown = $("dv-arrow").checked;
    s.showInputMessage = $("dv-im").checked;
    s.promptTitle = $("dv-it").value;
    s.prompt = $("dv-ib").value;
    s.showErrorMessage = $("dv-em").checked;
    s.errorStyle = $("dv-es").value;
    s.errorTitle = $("dv-et").value;
    s.error = $("dv-eb").value;
    return s;
  };

  const ok = async () => {
    err.textContent = "";
    const at = $("dv-at").value.trim();
    const sqref = all.checked && rule ? `${rule.sqref} ${at}` : at;
    try {
      // "Any value" lifts the rule, as in Excel; its messages are not kept without a rule to carry them.
      if ($("dv-allow").value === "any") await runEdit(el, { command: "clearDataValidation", sheet, sqref });
      else await runEdit(el, { command: "setDataValidation", sheet, sqref, spec: spec() });
    } catch (e) {
      err.textContent = cleanMessage(e);
      showTab(0, false);
      return;
    }
    edited(el);
    dlg.close();
  };

  dlg.addEventListener("click", (e) => {
    const b = e.target.closest?.("button[data-m]");
    if (!b || !dlg.contains(b)) return;
    if (b.dataset.m === "ok") void ok();
    else if (b.dataset.m === "cancel") dlg.close();
    else if (b.dataset.m === "clear") {
      err.textContent = "";
      defaults();
    }
  });
  // Enter in a field confirms, as in Excel; in a message box it is a line break.
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.target.tagName === "INPUT" && e.target.type !== "checkbox") {
      e.preventDefault();
      void ok();
    }
  });
  $("dv-allow").focus();
  await done;
}
