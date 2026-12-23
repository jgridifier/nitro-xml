// SPDX-License-Identifier: MIT
/**
 * Data > Text to Columns, Remove Duplicates, Subtotal and What-If Analysis (Goal Seek, Data Table) (#1466). Lazy: loaded by
 * `xlsx-rules.js` with the first of these commands. The engine plans (`host-data-tool`) and does the work, each as one
 * undo step; these dialogs collect the choices and show the plan while they change.
 */
import { hostAction } from "./autofilter.js";
import { confirmReplace } from "./xlsx-clip-ui.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const STYLE = `
.xg-dt{width:min(520px,calc(100vw - 24px))}
.xg-dt p{margin:0 0 8px}
.xg-dt fieldset{margin:0 0 10px;padding:6px 10px 8px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px))}
.xg-dt legend{padding:0 4px}
.xg-dt label.c{display:flex;align-items:center;gap:6px;padding:2px 0}
.xg-dt .row{display:flex;flex-wrap:wrap;gap:4px 16px;align-items:center}
.xg-dt .cols{max-height:min(240px,40vh);overflow:auto;margin:0 0 8px;padding:4px 8px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px))}
.xg-dt .grid{display:grid;grid-template-columns:auto 1fr;gap:8px 12px;align-items:center;margin-bottom:6px}
.xg-dt .grid label{display:contents}
.xg-dt .hint{min-height:1.4em;color:var(--mut,var(--nx-ink-muted,#605e5c))}
.xg-dt .prev{max-height:min(220px,34vh);overflow:auto;border:1px solid var(--bd,var(--nx-border,#c8c6c4));border-radius:var(--r,var(--nx-radius,4px))}
.xg-dt .prev table{border-collapse:collapse}
.xg-dt .prev :is(th,td){padding:2px 8px;border:1px solid var(--bd,var(--nx-border,#e1dfdd));text-align:left;white-space:pre;font-weight:400}
.xg-dt .prev th{position:sticky;top:0;background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)))}
.xg-dt .prev td.skip{opacity:.45;text-decoration:line-through}
.xg-dt .other{width:44px}
`;

const query = (el, spec) => hostAction(el, "host-data-tool", JSON.stringify(spec));

/** A dialog of this module: OK runs `ok`, which returns false to stay open; a refusal is shown in place. */
function dialog(el, testid, title, html, ok) {
  const sr = el.shadowRoot;
  if (!sr.querySelector("style[data-xg-dt]")) {
    const st = document.createElement("style");
    st.dataset.xgDt = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
  const { dlg, done } = openDialog(el, {
    testid,
    title,
    html: `${html}<p class="err" role="alert" data-testid="${testid}-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="${testid}-ok">OK</button><button type="button" data-testid="${testid}-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-dt");
  const err = dlg.querySelector(".err");
  const okBtn = dlg.querySelector(".foot .ok");
  let busy = false;
  const fail = (e) => {
    err.textContent = cleanMessage(e);
  };
  dlg.querySelector(`[data-testid="${testid}-cancel"]`).addEventListener("click", () => dlg.close());
  okBtn.addEventListener("click", async () => {
    // One press is one edit, however long it takes.
    if (busy) return;
    busy = true;
    err.textContent = "";
    try {
      if ((await ok()) !== false) dlg.close();
    } catch (e) {
      fail(e);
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
  return { dlg, done, fail, clear: () => (err.textContent = ""), $: (q) => dlg.querySelector(q), okBtn };
}

const check = (label, testid, on) => {
  const l = document.createElement("label");
  l.className = "c";
  const box = document.createElement("input");
  box.type = "checkbox";
  box.checked = on;
  box.dataset.testid = testid;
  l.append(box, label);
  return [l, box];
};

/** Runs `job` for the newest request only: an answer that arrives after a later change is dropped. */
const latest = (job, show, fail) => {
  let turn = 0;
  return async () => {
    const mine = ++turn;
    try {
      const answer = await job();
      if (mine === turn) show(answer);
    } catch (e) {
      if (mine === turn) fail(e);
    }
  };
};

// ---- Remove Duplicates ----

async function removeDuplicates(el) {
  let info;
  try {
    info = await query(el, { tool: "duplicates" });
  } catch (e) {
    await alertBox(el, "Remove Duplicates", cleanMessage(e));
    return;
  }
  let boxes = [];
  const spec = () => ({
    range: info.range,
    header: header.checked,
    columns: boxes.filter(([, b]) => b.checked).map(([c]) => c),
  });
  let message = "";
  const d = dialog(
    el,
    "remove-duplicates",
    "Remove Duplicates",
    `<p>To delete duplicate rows, select one or more columns that contain duplicates.</p>
<div class="row"><button type="button" data-testid="rd-all">Select All</button><button type="button" data-testid="rd-none">Unselect All</button><label class="c"><input type="checkbox" data-testid="rd-header">My data has headers</label></div>
<div class="cols" role="group" aria-label="Columns" style="margin-top:8px"></div>
<p class="hint" role="status" data-testid="rd-count"></p>`,
    async () => {
      const args = spec();
      const plan = await query(el, { tool: "duplicates", ...args });
      message = plan.message;
      if (plan.removed) {
        await runEdit(el, { command: "removeDuplicates", sheet: plan.sheet, row: plan.row, col: plan.col, ...args });
        edited(el);
      }
    },
  );
  const header = d.$("[data-testid=rd-header]");
  header.checked = info.header;
  // A table says itself whether its first row is a header.
  header.disabled = info.table;
  const count = d.$("[data-testid=rd-count]");
  const recount = latest(
    () => query(el, { tool: "duplicates", ...spec() }),
    (p) => {
      d.clear();
      const n = p.removed;
      count.textContent = n ? `${n} duplicate row${n === 1 ? "" : "s"} will be removed. ${p.unique} will stay.` : "No duplicate rows.";
      d.okBtn.disabled = false;
    },
    (e) => {
      count.textContent = "";
      d.okBtn.disabled = true;
      d.fail(e);
    },
  );
  const list = d.$(".cols");
  const names = () => {
    const on = new Map(boxes.map(([c, b]) => [c, b.checked]));
    boxes = info.columns.map((c) => {
      const label = header.checked && c.header ? c.header : `Column ${c.label}`;
      const [row, box] = check(label, `rd-col-${c.label}`, on.get(c.col) ?? true);
      box.addEventListener("change", recount);
      return [c.col, box, row];
    });
    list.replaceChildren(...boxes.map((b) => b[2]));
  };
  const all = (on) => () => {
    for (const [, b] of boxes) b.checked = on;
    void recount();
  };
  d.$("[data-testid=rd-all]").addEventListener("click", all(true));
  d.$("[data-testid=rd-none]").addEventListener("click", all(false));
  header.addEventListener("change", () => {
    names();
    void recount();
  });
  names();
  void recount();
  boxes[0]?.[1].focus();
  await d.done;
  if (message) await alertBox(el, "Remove Duplicates", message);
}

// ---- Text to Columns ----

const DELIMITERS = [
  ["tab", "Tab", "\t"],
  ["semicolon", "Semicolon", ";"],
  ["comma", "Comma", ","],
  ["space", "Space", " "],
];
const FORMATS = [
  ["general", "General"],
  ["text", "Text"],
  ["mdy", "Date: MDY"],
  ["dmy", "Date: DMY"],
  ["ymd", "Date: YMD"],
  ["skip", "Do not import"],
];

/** The delimiter that splits most of the sample rows, most likely first. */
function guessDelimiter(texts) {
  let best = ["", 0];
  for (const c of ["\t", ",", ";", "|", " "]) {
    const n = texts.filter((t) => t.includes(c)).length;
    if (n > best[1]) best = [c, n];
  }
  return best[0] || "\t";
}

async function textToColumns(el) {
  let first;
  try {
    first = await query(el, { tool: "split", delimiters: [] });
  } catch (e) {
    await alertBox(el, "Text to Columns", cleanMessage(e));
    return;
  }
  const guess = guessDelimiter(first.sample.map((r) => r.text));
  let formats = [];
  const d = dialog(
    el,
    "text-to-columns",
    "Text to Columns",
    `<div class="row" role="radiogroup" aria-label="Original data type"><label class="c"><input type="radio" name="tc-kind" value="delimited" data-testid="tc-delimited" checked>Delimited</label><label class="c"><input type="radio" name="tc-kind" value="fixed" data-testid="tc-fixed">Fixed width</label></div>
<fieldset data-s="delims"><legend>Delimiters</legend><div class="row" data-s="list"></div>
<div class="row"><label class="c"><input type="checkbox" data-testid="tc-consecutive">Treat consecutive delimiters as one</label><label class="c">Text qualifier<select data-testid="tc-qualifier"><option value="&quot;">"</option><option value="'">'</option><option value="">{none}</option></select></label></div></fieldset>
<fieldset data-s="fixed" hidden><legend>Column breaks</legend><label class="c">Break after characters<input type="text" data-testid="tc-breaks" placeholder="5, 12" inputmode="numeric"></label></fieldset>
<p class="hint">Choose each column's format above it.</p>
<div class="prev" tabindex="0" role="region" aria-label="Data preview" data-testid="tc-preview"><table><thead></thead><tbody></tbody></table></div>
<div class="grid" style="margin-top:10px"><label>Destination:<input type="text" data-testid="tc-destination" aria-label="Destination"></label></div>`,
    async () => {
      const args = spec();
      const plan = await query(el, { tool: "split", ...args });
      if (plan.replaces && !(await confirmReplace(el, "Text to Columns"))) return false;
      await runEdit(el, { command: "textToColumns", sheet: plan.sheet, ...args });
      edited(el);
    },
  );
  const q = (id) => d.$(`[data-testid=tc-${id}]`);
  const list = d.$("[data-s=list]");
  const delims = DELIMITERS.map(([id, label, c]) => {
    const [row, box] = check(label, `tc-${id}`, c === guess);
    list.append(row);
    return [c, box];
  });
  const known = DELIMITERS.some(([, , c]) => c === guess);
  const [otherRow, otherBox] = check("Other:", "tc-other", !known);
  const other = document.createElement("input");
  other.type = "text";
  other.maxLength = 1;
  other.className = "other";
  other.dataset.testid = "tc-other-char";
  other.setAttribute("aria-label", "Other delimiter");
  other.value = known ? "" : guess;
  // The box stays beside its check mark when the line wraps.
  const pair = document.createElement("span");
  pair.style.cssText = "display:inline-flex;align-items:center;gap:6px;white-space:nowrap";
  pair.append(otherRow, other);
  list.append(pair);
  q("consecutive").checked = guess === " ";
  q("destination").value = first.destination;
  const fixed = () => q("fixed").checked;
  const spec = () => {
    const base = { range: first.range, destination: q("destination").value, formats };
    if (fixed()) return { ...base, breaks: (q("breaks").value.match(/\d+/g) || []).map(Number).filter((n) => n > 0) };
    const delimiters = delims.filter(([, b]) => b.checked).map(([c]) => c);
    if (otherBox.checked && other.value) delimiters.push(other.value);
    return { ...base, delimiters, consecutive: q("consecutive").checked, qualifier: q("qualifier").value || null };
  };
  const refresh = latest(
    () => query(el, { tool: "split", ...spec() }),
    (p) => {
      d.clear();
      d.okBtn.disabled = false;
      const head = document.createElement("tr");
      for (let i = 0; i < p.columns; i++) {
        const th = document.createElement("th");
        const sel = document.createElement("select");
        sel.setAttribute("aria-label", `Format of column ${i + 1}`);
        sel.dataset.testid = `tc-format-${i + 1}`;
        for (const [v, l] of FORMATS) sel.add(new Option(l, v, false, v === (formats[i] || "general")));
        sel.addEventListener("change", () => {
          formats = Array.from({ length: Math.max(p.columns, formats.length) }, (_, k) => (k === i ? sel.value : formats[k] || "general"));
          for (const tr of body.rows) tr.cells[i]?.classList.toggle("skip", sel.value === "skip");
          void check2();
        });
        th.append(sel);
        head.append(th);
      }
      const active = d.dlg.getRootNode().activeElement?.dataset?.testid;
      d.$(".prev thead").replaceChildren(head);
      body.replaceChildren(
        ...p.sample.map((r) => {
          const tr = document.createElement("tr");
          for (let i = 0; i < p.columns; i++) {
            const td = tr.insertCell();
            td.textContent = r.fields[i] ?? "";
            td.classList.toggle("skip", formats[i] === "skip");
          }
          return tr;
        }),
      );
      if (active?.startsWith("tc-format-")) d.$(`[data-testid=${active}]`)?.focus();
    },
    (e) => {
      d.okBtn.disabled = true;
      d.fail(e);
    },
  );
  // A format or a destination only has to be valid; the preview stays as it is.
  const check2 = latest(
    () => query(el, { tool: "split", ...spec() }),
    () => {
      d.clear();
      d.okBtn.disabled = false;
    },
    (e) => {
      d.okBtn.disabled = true;
      d.fail(e);
    },
  );
  const body = d.$(".prev tbody");
  const kind = () => {
    d.$("[data-s=delims]").hidden = fixed();
    d.$("[data-s=fixed]").hidden = !fixed();
    void refresh();
  };
  for (const id of ["delimited", "fixed"]) q(id).addEventListener("change", kind);
  for (const [, b] of delims) b.addEventListener("change", refresh);
  for (const id of ["consecutive", "qualifier"]) q(id).addEventListener("change", refresh);
  otherBox.addEventListener("change", () => {
    if (otherBox.checked) other.focus();
    void refresh();
  });
  other.addEventListener("input", () => {
    otherBox.checked = other.value !== "";
    void refresh();
  });
  q("breaks").addEventListener("input", refresh);
  q("destination").addEventListener("input", check2);
  await refresh();
  q("delimited").focus();
  await d.done;
}

// ---- What-If Analysis ----

const field = (label, testid) => `<label>${label}<input type="text" data-testid="${testid}" aria-label="${label.replace(":", "")}" autocomplete="off"></label>`;

async function goalSeek(el) {
  const at = await query(el, { tool: "selection" });
  let found = null;
  const d = dialog(
    el,
    "goal-seek",
    "Goal Seek",
    `<div class="grid" data-s="ask">${field("Set cell:", "gs-goal")}${field("To value:", "gs-target")}${field("By changing cell:", "gs-input")}</div>
<div role="status" data-testid="gs-status"></div>`,
    async () => {
      if (found) {
        // The status page's OK: enter the answer, one undo step.
        await runEdit(el, { command: "setCellValue", sheet: found.sheet, row: found.row, col: found.col, value: found.input });
        edited(el);
        return true;
      }
      const goal = d.$("[data-testid=gs-goal]").value;
      const raw = d.$("[data-testid=gs-target]").value.trim().replace(/,/g, "");
      const target = raw === "" ? NaN : raw.endsWith("%") ? Number(raw.slice(0, -1)) / 100 : Number(raw);
      if (!Number.isFinite(target)) {
        d.$("[data-testid=gs-target]").focus();
        throw new Error("The target must be a number.");
      }
      const input = d.$("[data-testid=gs-input]").value;
      found = await query(el, { tool: "goal-seek", goal, input, target });
      const cell = (s) => s.trim().replace(/\$/g, "").toUpperCase();
      const say = [
        found.reached ? `Goal Seeking with Cell ${cell(goal)} found a solution.` : `Goal Seeking with Cell ${cell(goal)} may not have found a solution.`,
        `Target value: ${target}`,
        `Current value: ${Number(found.value.toPrecision(12))}`,
        `${cell(input)} becomes: ${Number(found.input.toPrecision(12))}`,
      ];
      d.$("[data-s=ask]").hidden = true;
      d.$("[data-testid=gs-status]").replaceChildren(
        ...say.map((t) => {
          const p = document.createElement("p");
          p.textContent = t;
          return p;
        }),
      );
      d.okBtn.focus();
      return false;
    },
  );
  d.$("[data-testid=gs-goal]").value = at.range.split(":")[0];
  d.$("[data-testid=gs-target]").focus();
  await d.done;
}

async function dataTable(el) {
  const at = await query(el, { tool: "selection" });
  if (!at.range.includes(":")) {
    await alertBox(el, "Data Table", "Select the input values and the formula cell with them first: at least two rows and two columns.");
    return;
  }
  const d = dialog(
    el,
    "data-table",
    "Data Table",
    `<p>Results fill the selection ${at.range}, below and to the right of its first row and column.</p>
<div class="grid">${field("Row input cell:", "dt-row")}${field("Column input cell:", "dt-col")}</div>`,
    async () => {
      const val = (id) => d.$(`[data-testid=${id}]`).value.trim() || null;
      await runEdit(el, { command: "createDataTable", sheet: at.sheet, range: at.range, rowInput: val("dt-row"), colInput: val("dt-col") });
      edited(el);
    },
  );
  d.$("[data-testid=dt-row]").focus();
  await d.done;
}

// ---- Subtotal ----

const FUNCTIONS = [
  ["sum", "Sum"],
  ["count", "Count"],
  ["average", "Average"],
  ["max", "Max"],
  ["min", "Min"],
  ["product", "Product"],
  ["countNumbers", "Count Numbers"],
  ["stdDev", "StdDev"],
  ["stdDevp", "StdDevp"],
  ["var", "Var"],
  ["varp", "Varp"],
];

async function subtotal(el) {
  let info;
  try {
    info = await query(el, { tool: "subtotal" });
  } catch (e) {
    await alertBox(el, "Subtotal", cleanMessage(e));
    return;
  }
  const at = { command: "subtotal", sheet: info.sheet, row: info.row, col: info.col, range: info.range, header: info.header };
  let boxes = [];
  const d = dialog(
    el,
    "subtotal",
    "Subtotal",
    `<div class="grid"><label>At each change in:<select data-testid="st-by"></select></label><label>Use function:<select data-testid="st-function">${FUNCTIONS.map(([v, l]) => `<option value="${v}">${l}</option>`).join("")}</select></label></div>
<p style="margin-top:8px">Add subtotal to:</p>
<div class="cols" role="group" aria-label="Add subtotal to"></div>
<label class="c"><input type="checkbox" data-testid="st-replace" checked>Replace current subtotals</label>
<p class="hint">Sort by the first choice before you start, so equal rows sit together.</p>`,
    async () => {
      const columns = boxes.filter(([c, b]) => b.checked && c !== Number(by.value)).map(([c]) => c);
      await runEdit(el, { ...at, groupBy: Number(by.value), function: fn.value, columns, replace: d.$("[data-testid=st-replace]").checked });
      edited(el);
    },
  );
  const by = d.$("[data-testid=st-by]");
  const fn = d.$("[data-testid=st-function]");
  const name = (c) => c.header || `Column ${c.label}`;
  by.append(...info.columns.map((c) => new Option(name(c), c.col)));
  fn.value = info.function;
  boxes = info.columns.map((c, i) => {
    const [row, box] = check(name(c), `st-col-${c.label}`, i === info.columns.length - 1);
    return [c.col, box, row];
  });
  d.$(".cols").append(...boxes.map((b) => b[2]));
  // The column that splits the groups holds their names, so it takes no total of its own.
  const own = () => {
    for (const [c, b] of boxes) b.disabled = c === Number(by.value);
  };
  by.addEventListener("change", own);
  own();
  const remove = document.createElement("button");
  remove.type = "button";
  remove.textContent = "Remove All";
  remove.dataset.testid = "subtotal-remove";
  remove.disabled = !info.has;
  remove.addEventListener("click", async () => {
    remove.disabled = true;
    try {
      await runEdit(el, { ...at, remove: true });
      edited(el);
      d.dlg.close();
    } catch (e) {
      remove.disabled = false;
      d.fail(e);
    }
  });
  d.$(".foot").prepend(remove);
  by.focus();
  await d.done;
}

const TOOLS = {
  "data.subtotal": subtotal,
  "data.remove-duplicates": removeDuplicates,
  "data.text-to-columns": textToColumns,
  "data.goal-seek": goalSeek,
  "data.data-table": dataTable,
};

export async function open(el, id) {
  if (el._readonly !== false || el.shadowRoot.querySelector(".xg-edit, .xfb-editing")) return;
  if (el._nxGridSel) await el._nxGridSel.settled();
  await TOOLS[id](el);
}
