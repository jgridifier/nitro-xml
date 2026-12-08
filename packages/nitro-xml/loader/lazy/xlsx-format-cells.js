// SPDX-License-Identifier: MIT
// Excel's Format Cells (Ctrl+1), Number tab, lazy: off the eager budget. The engine owns every rule: which code a
// category and its options stand for, whether Excel can use a code, and how the active cell looks in it
// (`format-cells`). This file draws the controls and sends the answer back as one command (one undo step):
// `format.number:<code>`. A code the engine refuses reopens the dialog with Excel's message.

const STYLE = `
.nx-fc{grid-template-columns:150px minmax(0,1fr);gap:4px 14px;min-width:420px}
.nx-fc select[size]{width:100%;font:inherit;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bd,var(--nx-border,#8a8886))}
.nx-fc-side{display:grid;gap:6px;align-content:start;min-width:0}
.nx-fc-side label{display:grid;gap:2px}
.nx-fc-side label.nx-fc-check{display:flex}
.nx-fc-side input[type=text],.nx-fc-side input[type=number],.nx-fc-side select{box-sizing:border-box;width:100%;font:inherit;color:inherit;background:var(--bg,var(--nx-bg,#fff));border:1px solid var(--bd,var(--nx-border,#8a8886));padding:2px 4px}
.nx-fc-sample{padding:6px 8px;min-height:1.4em;border:1px solid var(--bd,var(--nx-border,#c8c6c4));overflow-wrap:anywhere}
.nx-fc-err{grid-column:1/-1;color:var(--nx-danger,#a4262c);min-height:1.4em}
.nx-fc [hidden]{display:none!important}
`;
const PREFIX = "format.number:";

const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  if (props.testid) e.dataset.testid = props.testid;
  e.append(...kids);
  return e;
};

/** `inner(op, arg)` is the viewer's shellAction; `modal` is the shared dialog shell of xlsx-cell-shift.js. */
export async function formatCells({ inner, modal, refocus }) {
  const ask = (choice) => inner("format-cells", choice ? JSON.stringify({ choice }) : "");
  let info = await ask(null);
  let error = null;
  for (;;) {
    const answer = await dialog(modal, ask, info, error);
    if (!answer) return false;
    if (answer.info.error) {
      // Already refused by the engine while typing: say so again instead of sending it.
      [info, error] = [answer.info, answer.info.error];
      continue;
    }
    try {
      await inner("cmd", PREFIX + answer.info.code);
      refocus();
      return true;
    } catch (e) {
      if (!e || e.code !== "numfmt_failed") {
        refocus();
        throw e;
      }
      [info, error] = [await ask(answer.info.choice), e.message];
    }
  }
}

function dialog(modal, ask, first, firstError) {
  let cur = first;
  let seq = 0;
  const category = el("select", { size: 11, testid: "fmt-category" });
  category.setAttribute("aria-label", "Category");
  category.dataset.autofocus = "";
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
    try {
      const r = await ask({ ...cur.choice, ...patch });
      if (mine === seq) render(r);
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
      dlg.style.maxWidth = "min(560px,94%)";
      const side = el("div", { className: "nx-fc-side" }, el("div", {}, "Sample", sample), ...rows);
      const body = el("div", { className: "nx-cs-body nx-fc" }, el("style", { textContent: STYLE }), category, side, err);
      render(first, firstError);
      return body;
    },
    [["OK", () => ({ info: cur }), true], ["Cancel", null]],
    "dialog",
    true,
  );
}
