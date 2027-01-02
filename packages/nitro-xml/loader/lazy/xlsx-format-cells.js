// SPDX-License-Identifier: MIT
// Excel's Format Cells (Ctrl+1), lazy: off the eager budget. The engine owns every rule: which code a category and
// its options stand for, whether Excel can use a code, how the active cell looks in it, and what each selected
// cell holds for the other tabs (`format-cells`). This file draws the controls (Number here; Alignment, Font and
// Fill in xlsx-format-cells-tabs.js) and sends the answer back as one command (one undo step): `format.apply:<json>`
// with only the fields the person changed. A refusal from the engine reopens the dialog with its message, and
// everything typed so far. A merge that would discard values asks first (`merge_discards_values`).
import { buildTabs, makeModel, specOf } from "./xlsx-format-cells-tabs.js";

const STYLE = `
.nx-fc{display:grid;grid-template-columns:150px minmax(0,1fr);gap:4px 14px;min-width:420px;min-height:250px;align-content:start}
.nx-fc[hidden]{display:none!important}
.nx-fc select[size]{width:100%;font:inherit;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bds,var(--nx-border-strong,#8a8886))}
.nx-fc-side{display:grid;gap:6px;align-content:start;min-width:0}
.nx-fc-side label{display:grid;gap:2px}
.nx-fc-side label.nx-fc-check{display:flex}
.nx-fc-side input[type=text],.nx-fc-side input[type=number],.nx-fc-side select{box-sizing:border-box;width:100%;font:inherit;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bds,var(--nx-border-strong,#8a8886));padding:2px 4px}
.nx-fc-sample{padding:6px 8px;min-height:1.4em;border:1px solid var(--bd,var(--nx-border,#c8c6c4));overflow-wrap:anywhere}
.nx-fc-err{grid-column:1/-1;color:var(--nx-danger,#a4262c);min-height:1.4em}
.nx-fc [hidden]{display:none!important}
`;
const PREFIX = "format.apply:";

const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  if (props.testid) e.dataset.testid = props.testid;
  e.append(...kids);
  return e;
};

/** `inner(op, arg)` is the viewer's shellAction; `modal` is the shared dialog shell of xlsx-cell-shift.js. */
export async function formatCells({ inner, modal, refocus, confirmMerge, tab = 0, fontNames }) {
  const ask = (choice) => inner("format-cells", choice ? JSON.stringify({ choice }) : "");
  const first = await ask(null);
  // `num` is the Number tab (the engine's last answer, and whether it was used); `model` is every other field.
  const num = { info: first, touched: false };
  const model = makeModel(first.state, first.theme);
  // Ctrl+Shift+F / Ctrl+Shift+P open the dialog on the Font tab (index 2) instead of Number.
  model.tab = tab;
  // The Font tab lists the host's names (`fontNames`, font-names.js) when it set them.
  if (fontNames && fontNames.length) model.fontNames = fontNames;
  let error = null;
  for (;;) {
    const answer = await dialog(modal, ask, num, model, error);
    if (!answer) return false;
    if (num.touched && num.info.error) {
      // Already refused by the engine while typing: say so again instead of sending it.
      error = num.info.error;
      continue;
    }
    const spec = specOf(model) || {};
    if (num.touched) spec.numFmt = num.info.code;
    if (!Object.keys(spec).length) {
      refocus();
      return false;
    }
    const send = (s) => inner("cmd", PREFIX + JSON.stringify(s));
    try {
      try {
        await send(spec);
      } catch (e) {
        if (!e || e.code !== "merge_discards_values") throw e;
        // Cancel applies nothing, format included: the dialog comes back with everything typed so far.
        if (!(await confirmMerge())) continue;
        await send({ ...spec, confirm: true });
      }
      refocus();
      return true;
    } catch (e) {
      if (!e || e.code !== "numfmt_failed") {
        refocus();
        throw e;
      }
      if (num.touched) num.info = await ask(num.info.choice);
      error = e.message;
    }
  }
}

function dialog(modal, ask, num, model, firstError) {
  let cur = num.info;
  const first = cur;
  let seq = 0;
  const category = el("select", { size: 12, testid: "fmt-category" });
  category.setAttribute("aria-label", "Category");
  // The dialog's first focus goes to the Category list, or to the selected tab when it opens on another one.
  if (model.tab === 0) category.dataset.autofocus = "";
  const sample = el("div", { className: "nx-fc-sample", testid: "fmt-sample" });
  sample.setAttribute("aria-live", "polite");
  const decimals = el("input", { type: "number", min: 0, step: 1, testid: "fmt-decimals" });
  const thousands = el("input", { type: "checkbox", testid: "fmt-thousands" });
  const negative = el("select", { testid: "fmt-negative" });
  const symbol = el("select", { testid: "fmt-symbol" });
  const types = el("select", { size: 6, testid: "fmt-types" });
  const custom = el("input", { type: "text", spellcheck: false, testid: "fmt-custom" });
  const err = el("div", { className: "nx-fc-err", testid: "fmt-error" });
  err.setAttribute("role", "alert");
  const row = (text, input, key, cls = "") => {
    const l = el("label", { className: cls }, ...(cls ? [input, text] : [text, input]));
    l.dataset.row = key;
    return l;
  };
  const rows = [
    row("Decimal places:", decimals, "decimals"),
    row("Use 1000 Separator (,)", thousands, "thousands", "nx-fc-check"),
    row("Symbol:", symbol, "symbol"),
    row("Negative numbers:", negative, "negative"),
    row("Type:", types, "types"),
    row("Type (format code):", custom, "custom"),
  ];
  const fill = (select, labels, at) => {
    select.replaceChildren(...labels.map((t, i) => el("option", { value: i, textContent: t })));
    select.selectedIndex = at;
  };
  const render = (r, error) => {
    cur = r;
    const c = r.choice;
    if (!category.options.length) fill(category, r.categories, 0);
    category.value = String(r.categories.indexOf(c.category));
    sample.textContent = r.sample;
    err.textContent = error || r.error || "";
    for (const x of rows) x.hidden = !r.uses[x.dataset.row];
    decimals.value = c.decimals;
    thousands.checked = c.thousands;
    fill(negative, r.negatives, c.negative);
    fill(symbol, ["None", ...r.symbols], c.symbol == null ? 0 : r.symbols.indexOf(c.symbol) + 1);
    fill(types, r.types.map((t) => t.sample || t.code), c.kind);
    types.title = r.types.map((t) => t.code).join("\n");
    if (custom.getRootNode().activeElement !== custom) custom.value = c.category === "Custom" ? c.custom : r.code;
  };
  const change = async (patch) => {
    const mine = ++seq;
    num.touched = true;
    try {
      const r = await ask({ ...cur.choice, ...patch });
      if (mine === seq) render((num.info = r));
    } catch (e) {
      if (mine === seq) err.textContent = e.message;
    }
  };
  category.addEventListener("change", () => {
    const name = cur.categories[category.selectedIndex];
    // Custom starts from the code in force, as Excel does.
    change(name === "Custom" ? { category: name, custom: cur.code } : { category: name });
  });
  decimals.addEventListener("input", () => decimals.value !== "" && change({ decimals: Number(decimals.value) }));
  thousands.addEventListener("change", () => change({ thousands: thousands.checked }));
  negative.addEventListener("change", () => change({ negative: negative.selectedIndex }));
  symbol.addEventListener("change", () => change({ symbol: symbol.selectedIndex ? cur.symbols[symbol.selectedIndex - 1] : null }));
  types.addEventListener("change", () => change({ kind: types.selectedIndex }));
  custom.addEventListener("input", () => change({ category: "Custom", custom: custom.value }));
  return modal(
    "Format Cells",
    (dlg) => {
      dlg.dataset.testid = "format-cells-dialog";
      dlg.dataset.freeTab = "1";
      dlg.style.maxWidth = "min(640px,94%)";
      const side = el("div", { className: "nx-fc-side" }, el("div", {}, "Sample", sample), ...rows);
      const numberPanel = el("div", { className: "nx-fc", role: "tabpanel", testid: "fmt-panel-number" }, category, side);
      const body = el("div", { className: "nx-cs-body" }, el("style", { textContent: STYLE }), buildTabs(model, numberPanel), err);
      render(first, firstError);
      if (model.tab !== 0) body.querySelector('[role="tab"][aria-selected="true"]').dataset.autofocus = "";
      return body;
    },
    [["OK", () => ({ ok: true }), true], ["Cancel", null]],
    "dialog",
    true,
  );
}
