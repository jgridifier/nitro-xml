// SPDX-License-Identifier: MIT
// The Formulas tab's own behaviour, lazy: off the eager budget. The engine owns the rules (F4 and the reference
// cycle, the function list `host-functions`, `host-insert-function`, the `defineName` edit, Go To Special's
// precedents and dependents); this file draws what has no engine markup: the Insert Function dialog (Shift+F3 and the
// fx button), the Name Manager (Ctrl+F3) and Define Name dialogs, and the keys F4 (cycle a reference while a formula
// is edited, otherwise repeat the last action), Shift+F3 and F9.
import { hostAction } from "./autofilter.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const STYLE = `
.xg-if{width:min(520px,calc(100vw - 24px))}
.xg-if .fl,.xg-nm .nl{display:grid;align-content:start;max-height:220px;min-height:120px;overflow:auto;margin:4px 0;padding:2px 0;border:1px solid var(--bd,var(--nx-border,#c8c6c4))}
.xg-if .fl [role=option]{padding:2px 8px;cursor:default}
.xg-if .fl [role=option][aria-selected=true]{background:var(--sel,var(--nx-sel,color-mix(in srgb,var(--nx-accent,#107c41) 14%,transparent)))}
.xg-if .syn{min-height:2.6em;margin:4px 0 0;font-family:var(--nx-font-mono,ui-monospace,Consolas,monospace);overflow-wrap:anywhere}
.xg-if .empty,.xg-nm .empty{padding:4px 8px;color:var(--mut,var(--nx-ink-muted,#605e5c))}
.xg-nm{width:min(560px,calc(100vw - 24px))}
.xg-nm .nl [role=row]{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,2fr) minmax(0,1fr);gap:12px;padding:2px 8px}
.xg-nm .nl .h{font-weight:600}
.xg-nm .nl span,.xg-dn label{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.xg-dn{width:min(420px,calc(100vw - 24px))}
.xg-dn label{margin:0 0 8px}
`;

const RECENT_MAX = 10;
const MOST_RECENT = "Most Recently Used";

const inField = (e) => e.composedPath().some((n) => n.localName === "input" || n.localName === "select" || n.localName === "dialog");

function addStyle(el) {
  const sr = el.shadowRoot;
  if (sr.querySelector("style[data-xg-fm]")) return;
  const st = document.createElement("style");
  st.dataset.xgFm = "";
  st.textContent = STYLE;
  sr.appendChild(st);
}

/** The function list the engine implements: `{categories, functions: [{name, category, syntax}]}`, read once. */
async function catalog(el) {
  if (!el._nxFunctionCatalog) el._nxFunctionCatalog = await hostAction(el, "host-functions");
  return el._nxFunctionCatalog;
}

/** Insert Function: search, category, list, syntax line. OK puts `NAME(` at the caret and leaves the cell editing. */
export async function openInsertFunction(el) {
  addStyle(el);
  const { categories, functions } = await catalog(el);
  const recent = (el._nxRecentFunctions ||= []);
  const { dlg, done } = openDialog(el, {
    testid: "insert-function-dialog",
    title: "Insert Function",
    html: `<label>Search for a function:<input type="text" role="combobox" aria-expanded="true" aria-controls="xg-if-list" spellcheck="false" autocomplete="off" data-testid="insert-function-search"></label>
<label>Or select a category:<select data-testid="insert-function-category"></select></label>
<div id="xg-if-label">Select a function:</div>
<div class="fl" id="xg-if-list" role="listbox" aria-labelledby="xg-if-label" data-testid="insert-function-list"></div>
<p class="syn" aria-live="polite" data-testid="insert-function-syntax"></p>
<p class="err" role="alert" data-testid="insert-function-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="insert-function-ok">OK</button><button type="button" data-testid="insert-function-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-if");
  const search = dlg.querySelector("input");
  const select = dlg.querySelector("select");
  const list = dlg.querySelector(".fl");
  const syntax = dlg.querySelector(".syn");
  const err = dlg.querySelector(".err");
  const kinds = [...(recent.length ? [MOST_RECENT] : []), "All", ...categories];
  select.replaceChildren(...kinds.map((k) => Object.assign(document.createElement("option"), { value: k, textContent: k })));
  select.value = kinds[0];
  const byName = new Map(functions.map((f) => [f.name, f]));
  let shown = [];
  let at = 0;

  const paint = () => {
    list.replaceChildren(
      ...shown.map((f, i) => {
        const row = document.createElement("div");
        row.setAttribute("role", "option");
        row.id = `xg-if-${i}`;
        row.dataset.testid = "insert-function-option";
        row.dataset.name = f.name;
        row.textContent = f.name;
        row.setAttribute("aria-selected", String(i === at));
        row.addEventListener("click", () => pick(i));
        row.addEventListener("dblclick", () => dlg.querySelector(".ok").click());
        return row;
      }),
    );
    if (!shown.length) list.insertAdjacentHTML("beforeend", `<div class="empty">No functions found</div>`);
    const f = shown[at];
    syntax.textContent = f ? f.syntax || `${f.name}(…)` : "";
    if (f) search.setAttribute("aria-activedescendant", `xg-if-${at}`);
    else search.removeAttribute("aria-activedescendant");
    list.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  };
  const pick = (i) => {
    at = Math.max(0, Math.min(shown.length - 1, i));
    err.textContent = "";
    for (const [n, row] of [...list.querySelectorAll("[role=option]")].entries()) row.setAttribute("aria-selected", String(n === at));
    const f = shown[at];
    syntax.textContent = f ? f.syntax || `${f.name}(…)` : "";
    if (f) search.setAttribute("aria-activedescendant", `xg-if-${at}`);
    list.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  };
  const refresh = () => {
    const q = search.value.trim().toUpperCase();
    // A search looks through every function, as Excel's does; the category only narrows an empty search.
    const pool = q ? functions : select.value === MOST_RECENT ? recent.map((n) => byName.get(n)).filter(Boolean) : select.value === "All" ? functions : functions.filter((f) => f.category === select.value);
    shown = q ? pool.filter((f) => f.name.includes(q)).sort((a, b) => Number(b.name.startsWith(q)) - Number(a.name.startsWith(q)) || (a.name < b.name ? -1 : 1)) : pool;
    at = 0;
    err.textContent = "";
    paint();
  };

  search.addEventListener("input", () => {
    if (search.value.trim() && select.value !== "All") select.value = "All";
    refresh();
  });
  select.addEventListener("change", () => {
    search.value = "";
    refresh();
  });
  search.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      pick(at + (e.key === "ArrowDown" ? 1 : -1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      dlg.querySelector(".ok").click();
    }
  });
  dlg.querySelector("[data-testid=insert-function-cancel]").addEventListener("click", () => dlg.close());
  let chosen = null;
  dlg.querySelector(".ok").addEventListener("click", () => {
    const f = shown[at];
    if (!f) {
      err.textContent = "Select a function.";
      search.focus();
      return;
    }
    chosen = f.name;
    dlg.close();
  });
  refresh();
  search.focus();
  await done;
  if (chosen) await insertFunction(el, chosen);
}

/** Put `NAME(` into the cell being edited (or start a formula) and remember the name for Most Recently Used. */
async function insertFunction(el, name) {
  try {
    const grid = el._nxGridSel;
    if (grid) await grid.settled();
    await el.shellAction("host-insert-function", name);
  } catch (e) {
    await alertBox(el, "Insert Function", cleanMessage(e));
    return;
  }
  const recent = (el._nxRecentFunctions ||= []);
  recent.unshift(name);
  el._nxRecentFunctions = [...new Set(recent)].slice(0, RECENT_MAX);
}

/** Define Name: a name and what it refers to (the selection by default). Resolves true once the name is defined. */
export async function openDefineName(el) {
  addStyle(el);
  let refers;
  try {
    refers = (await hostAction(el, "host-selection-formula")).formula;
  } catch (e) {
    await alertBox(el, "Define Name", cleanMessage(e));
    return false;
  }
  const { dlg, done } = openDialog(el, {
    testid: "define-name-dialog",
    title: "New Name",
    html: `<label>Name:<input type="text" spellcheck="false" autocomplete="off" data-testid="define-name-name"></label>
<label>Refers to:<input type="text" spellcheck="false" autocomplete="off" data-testid="define-name-refers"></label>
<p class="err" role="alert" data-testid="define-name-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="define-name-ok">OK</button><button type="button" data-testid="define-name-cancel">Cancel</button></div>`,
  });
  dlg.classList.add("xg-dn");
  const [name, formula] = dlg.querySelectorAll("input");
  const err = dlg.querySelector(".err");
  formula.value = `=${refers}`;
  let defined = false;
  const ok = dlg.querySelector(".ok");
  ok.addEventListener("click", async () => {
    try {
      await runEdit(el, { command: "defineName", name: name.value.trim(), formula: formula.value.trim().replace(/^=/, "") });
    } catch (e) {
      // Excel keeps the dialog open and says why (a name already taken, one that is not valid, a bad reference).
      err.textContent = cleanMessage(e);
      name.focus();
      return;
    }
    defined = true;
    dlg.close();
  });
  for (const input of [name, formula]) {
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        ok.click();
      }
    });
  }
  dlg.querySelector("[data-testid=define-name-cancel]").addEventListener("click", () => dlg.close());
  name.focus();
  await done;
  if (defined) {
    edited(el);
    el._nxGridSel?.nameBox();
    el._nxGridSel?.toast(`Defined name ${name.value.trim()}`);
  }
  return defined;
}

/** Name Manager: the names of the workbook, with New. (Edit, Delete and Filter are not built yet.) */
export async function openNameManager(el) {
  addStyle(el);
  for (;;) {
    const names = (await hostAction(el, "host-names")).names;
    const { dlg, done } = openDialog(el, {
      testid: "name-manager-dialog",
      title: "Name Manager",
      html: `<div class="nl" role="table" aria-label="Defined names" data-testid="name-manager-list"><div role="row" class="h"><span role="columnheader">Name</span><span role="columnheader">Refers To</span><span role="columnheader">Scope</span></div></div>
<div class="foot"><button type="button" data-testid="name-manager-new">New…</button><button type="button" class="ok" data-testid="name-manager-close">Close</button></div>`,
    });
    dlg.classList.add("xg-nm");
    const rows = dlg.querySelector(".nl");
    if (!names.length) rows.insertAdjacentHTML("beforeend", `<div class="empty">No defined names</div>`);
    for (const n of names) {
      const row = document.createElement("div");
      row.setAttribute("role", "row");
      row.dataset.testid = "name-manager-row";
      row.dataset.name = n.name;
      for (const text of [n.name, n.ref, n.scope]) {
        const cell = document.createElement("span");
        cell.setAttribute("role", "cell");
        cell.textContent = text;
        cell.title = text;
        row.appendChild(cell);
      }
      rows.appendChild(row);
    }
    let again = false;
    dlg.querySelector("[data-testid=name-manager-new]").addEventListener("click", () => {
      again = true;
      dlg.close();
    });
    dlg.querySelector("[data-testid=name-manager-close]").addEventListener("click", () => dlg.close());
    dlg.querySelector(".ok").focus();
    await done;
    // New… closes the manager, defines the name, and comes back to the list with it in.
    if (!again) return;
    await openDefineName(el);
  }
}

/** Trace Precedents / Dependents: arrows, one level further with each press, until Remove Arrows. */
async function trace(el, type) {
  if (el._nxGridSel) await el._nxGridSel.settled();
  const { added } = await hostAction(el, "host-trace", type);
  // The cells did not change, so the page would keep the frame it has.
  if (el.document) el.document._nxPainted = 0;
  el._tick();
  if (added || type === "remove") return;
  const what = type === "precedents" ? "The active cell must hold a formula that refers to cells, or its arrows are all drawn already." : "No formula refers to the active cell, or its arrows are all drawn already.";
  await alertBox(el, type === "precedents" ? "Trace Precedents" : "Trace Dependents", what);
}

/** Formulas > Evaluate Formula: the formula with the part that is worked out next underlined, and the answer put in its place. */
async function openEvaluate(el) {
  if (el._nxGridSel) await el._nxGridSel.settled();
  let now;
  try {
    now = await hostAction(el, "host-evaluate", "start");
  } catch (e) {
    await alertBox(el, "Evaluate Formula", cleanMessage(e));
    return;
  }
  const { dlg, done } = openDialog(el, {
    testid: "evaluate-formula",
    title: "Evaluate Formula",
    html: `<p style="margin:0 0 4px" data-testid="ef-cell"></p>
<div data-testid="ef-formula" role="status" tabindex="0" aria-label="Evaluation" style="min-height:84px;max-height:220px;overflow:auto;padding:8px;font:13px/1.6 var(--nx-font-mono,Consolas,monospace);overflow-wrap:anywhere;white-space:pre-wrap;border:1px solid var(--bd,var(--nx-border,#8a8886));border-radius:var(--r,4px)"></div>
<p class="cfd-h" style="margin-top:6px">Evaluate works out the underlined part. The most recent result is in italics.</p>
<p class="err" role="alert" data-testid="ef-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="ef-next">Evaluate</button><button type="button" data-testid="ef-close">Close</button></div>`,
  });
  const $ = (id) => dlg.querySelector(`[data-testid=${id}]`);
  const next = $("ef-next");
  const show = (last) => {
    $("ef-cell").textContent = now.cell;
    const box = $("ef-formula");
    box.replaceChildren();
    const put = (tag, text) => {
      if (!text) return;
      const n = document.createElement(tag);
      n.textContent = text;
      box.append(n);
    };
    // The result stands where the part it came from began.
    const all = now.before + now.part + now.after;
    const cut = last && all.startsWith(last.before) && all.endsWith(last.after) ? [last.before.length, all.length - last.after.length] : [0, 0];
    const [a, b] = [now.before.length, now.before.length + now.part.length];
    const edges = [...new Set([0, a, b, ...cut, all.length])].sort((x, y) => x - y);
    for (let i = 1; i < edges.length; i++) {
      const [from, to] = [edges[i - 1], edges[i]];
      const under = from >= a && to <= b && !now.done;
      const fresh = from >= cut[0] && to <= cut[1];
      const text = all.slice(from, to);
      if (under && fresh) {
        const u = document.createElement("u");
        const em = document.createElement("i");
        em.textContent = text;
        u.append(em);
        box.append(u);
      } else put(under ? "u" : fresh ? "i" : "span", text);
    }
    next.textContent = now.done ? "Restart" : "Evaluate";
  };
  next.addEventListener("click", async () => {
    const before = now;
    try {
      now = await hostAction(el, "host-evaluate", now.done ? "restart" : "step");
      show(before.done ? null : before);
    } catch (e) {
      $("ef-error").textContent = cleanMessage(e);
    }
  });
  $("ef-close").addEventListener("click", () => dlg.close());
  show(null);
  next.focus();
  await done;
  await hostAction(el, "host-evaluate", "close");
}

/** Ctrl+[ / Ctrl+]: select the cells the active cell's formula reads, or the cells that read it. */
async function goToLinked(el, type) {
  await (await import("./xlsx-special.js")).runSpecial(el, { type, levels: "direct" });
}

export function attach(el) {
  if (el._nxFormulasTab) return;
  el._nxFormulasTab = 1;
  const sr = el.shadowRoot;
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  // A refusal reaches the host as an error and never as an unhandled rejection.
  const fail = (error) => el._emitError(error);
  const run = (id) =>
    el.shellAction("cmd", id).then((r) => {
      if (r && r.pe) fail(Object.assign(new Error(r.pe.message), { code: r.pe.code }));
    }, fail);

  // F4, Shift+F3 and F9, in the capture phase and before the grid, the input proxy and the shell's own key path.
  el.addEventListener(
    "keydown",
    (e) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing || inField(e)) return;
      if (e.key === "F4" && !e.shiftKey) {
        // The engine decides: a formula being edited cycles the reference at the caret, anything else repeats.
        e.preventDefault();
        e.stopImmediatePropagation();
        void run("edit.repeat");
      } else if (e.key === "F3" && e.shiftKey) {
        e.preventDefault();
        e.stopImmediatePropagation();
        void openInsertFunction(el).catch(fail);
      } else if (e.key === "F9" && !e.shiftKey && !editing()) {
        e.preventDefault();
        e.stopImmediatePropagation();
        void run("formulas.calculate-now");
      }
    },
    true,
  );

  // The fx button and the ribbon's Formulas tab are shell actions the engine does not draw dialogs for.
  const inner = el.shellAction.bind(el);
  el.shellAction = async (op, arg = "") => {
    if (op === "formula-fx") {
      await openInsertFunction(el);
      return { ui: null };
    }
    if (op === "cmd") {
      if (arg === "formulas.insert-function") {
        await openInsertFunction(el);
        return { ui: null };
      }
      const closed = {
        "formulas.name-manager": () => openNameManager(el),
        "formulas.define-name": () => openDefineName(el),
        "formulas.trace-precedents": () => trace(el, "precedents"),
        "formulas.trace-dependents": () => trace(el, "dependents"),
        "formulas.remove-arrows": () => trace(el, "remove"),
        "formulas.go-to-precedents": () => goToLinked(el, "precedents"),
        "formulas.go-to-dependents": () => goToLinked(el, "dependents"),
        "formulas.evaluate": () => openEvaluate(el),
      }[arg];
      if (closed) {
        // These act on the selection, not on text being typed.
        if (!editing()) await closed();
        return { ui: null };
      }
    }
    return inner(op, arg);
  };
}
