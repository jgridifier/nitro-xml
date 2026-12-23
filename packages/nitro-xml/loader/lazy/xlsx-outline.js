// SPDX-License-Identifier: MIT
/**
 * Data > Outline (#1466): the +/- buttons and level numbers beside the headers, and the Rows / Columns question of
 * Group and Ungroup when the selection is neither. The engine owns the groups (`setOutline`); this file asks for them
 * (`host-outline`) after an edit or a sheet change and draws them next to the headers on screen. A sheet with no groups
 * costs one small query per edit and nothing per frame.
 */
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";
import { alertBox } from "./xlsx-names.js";

const STEP = 16; // px per level
const PAD = 4;
const STYLE = `
.xg-ol{position:absolute;z-index:4;overflow:hidden;background:var(--nx-bg-subtle,var(--bg2,#f3f2f1));color:var(--fg,var(--nx-ink,#242424));font:10px/1 var(--fnt,var(--nx-font-sans,"Segoe UI",system-ui,sans-serif));user-select:none}
.xg-ol button{position:absolute;box-sizing:border-box;width:13px;height:13px;padding:0;display:grid;place-items:center;font:inherit;color:inherit;background:var(--nx-surface-3,var(--bg,var(--nx-bg,#fff)));border:1px solid var(--bd,var(--nx-border,#8a8886));border-radius:2px;cursor:pointer}
.xg-ol button:hover{border-color:var(--acc,var(--nx-accent,#107c41));color:var(--acc,var(--nx-accent,#107c41))}
.xg-ol i{position:absolute;pointer-events:none;border:0 solid var(--mut,var(--nx-ink-muted,#605e5c))}
.xg-ol .clip{position:absolute;overflow:hidden}
`;

const colIndex = (label) => [...label.toUpperCase()].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0) - 1;
const colLabel = (i) => {
  let s = "";
  for (let n = i + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
};

/**
 * The sheet's groups, on the channel for plain reads: `hostAction` counts as a change to the document, and this is asked
 * again whenever that count moves, so asking through it never came to rest.
 */
async function readOutline(d) {
  if (!d._worker || typeof d._request !== "function") return d.shellAction("host-outline", "");
  const msg = await d._request("cell-text", () => d._worker.postMessage({ type: "cell-text", va: "host-outline", arg: "" }));
  return JSON.parse(msg.result || "{}");
}

/** Group or Ungroup: whole rows or columns go straight to the engine; for cells Excel asks which. */
async function groupCells(el, id) {
  const refs = el._nxGridSel ? el._nxGridSel.getRangeRefs() : [];
  const title = id === "data.group" ? "Group" : "Ungroup";
  const m = /^([A-Z]+)(\d+)(?::([A-Z]+)(\d+))?$/.exec(refs[0] || "");
  if (refs.length > 1) {
    await alertBox(el, title, "That command cannot be used on multiple selections.");
    return true;
  }
  if (!m) return false;
  const { dlg, done } = openDialog(el, {
    testid: "outline-axis",
    title,
    html: `<div role="radiogroup" aria-label="${title}"><label style="display:flex;gap:6px;align-items:center"><input type="radio" name="ol-axis" value="row" checked data-testid="ol-rows">Rows</label><label style="display:flex;gap:6px;align-items:center;margin-top:4px"><input type="radio" name="ol-axis" value="col" data-testid="ol-cols">Columns</label></div>
<p class="err" role="alert" data-testid="ol-error"></p>
<div class="foot"><button type="button" class="ok" data-testid="ol-ok">OK</button><button type="button" data-testid="ol-cancel">Cancel</button></div>`,
  });
  dlg.style.width = "min(260px,calc(100vw - 24px))";
  const ok = dlg.querySelector(".ok");
  dlg.querySelector("[data-testid=ol-cancel]").addEventListener("click", () => dlg.close());
  ok.addEventListener("click", async () => {
    const axis = dlg.querySelector("input:checked").value;
    const [a, b] = axis === "row" ? [Number(m[2]) - 1, Number(m[4] ?? m[2]) - 1] : [colIndex(m[1]), colIndex(m[3] ?? m[1])];
    try {
      await runEdit(el, { command: "setOutline", sheet: el.document._position.sheet, axis, action: title.toLowerCase(), from: Math.min(a, b), to: Math.max(a, b) });
      edited(el);
      dlg.close();
    } catch (e) {
      dlg.querySelector(".err").textContent = cleanMessage(e);
    }
  });
  dlg.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      ok.click();
    }
  });
  dlg.querySelector("input:checked").focus();
  await done;
  return true;
}

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxOutline) return;
  el._nxOutline = 1;
  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);

  let data = { rows: [], cols: [] };
  let gen = 0;
  let asked = "";
  let asking = false;
  let drawn = "";
  let raf = 0;
  let mo = null;
  const panes = { row: null, col: null };
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const report = (e) => el._emitError(e);
  const sheet = () => el.document?._position?.sheet;
  const depth = (list) => list.reduce((n, g) => Math.max(n, g.level), 0);

  const send = (spec) =>
    runEdit(el, { command: "setOutline", sheet: sheet(), ...spec }).then(() => {
      edited(el);
      gen++;
      schedule();
    }, report);

  const pane = (axis) => {
    if (panes[axis]) return panes[axis];
    const box = document.createElement("div");
    box.className = "xg-ol";
    box.dataset.nxUi = "";
    box.dataset.testid = `outline-${axis === "row" ? "rows" : "columns"}`;
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", axis === "row" ? "Row outline" : "Column outline");
    // A press here is not a press on the sheet, and the sheet keeps the keyboard.
    for (const type of ["pointerdown", "pointerup", "mousedown", "dblclick"]) {
      box.addEventListener(type, (e) => {
        e.stopPropagation();
        if (type === "mousedown") e.preventDefault();
      });
    }
    v.appendChild(box);
    return (panes[axis] = box);
  };

  /** Room for the levels, taken from the grid (its size observer lays it out again). */
  const reserve = (w, h) => {
    const [ml, mt] = [w ? `${w}px` : "", h ? `${h}px` : ""];
    if (v.style.marginLeft !== ml) v.style.marginLeft = ml;
    if (v.style.marginTop !== mt) v.style.marginTop = mt;
  };

  const button = (label, name, x, y, act, testid) => {
    const b = document.createElement("button");
    b.type = "button";
    b.tabIndex = -1;
    b.textContent = label;
    b.title = name;
    b.setAttribute("aria-label", name);
    if (testid) b.dataset.testid = testid;
    b.style.left = `${Math.round(x)}px`;
    b.style.top = `${Math.round(y)}px`;
    b.addEventListener("click", act);
    return b;
  };

  function drawAxis(axis, list, heads, box, corner, size) {
    const row = axis === "row";
    const levels = depth(list);
    const pane_ = pane(axis);
    const at = (level) => PAD + (level - 1) * STEP;
    const thick = PAD * 2 + levels * STEP + STEP;
    pane_.style.cssText = row
      ? `left:${-thick}px;top:0;width:${thick}px;height:${size}px`
      : `top:${-thick}px;left:0;height:${thick}px;width:${size}px`;
    const parts = [];
    for (let n = 1; n <= levels + 1; n++) {
      const cross = Math.max(1, (corner - 13) / 2);
      parts.push(
        button(String(n), `Show ${row ? "row" : "column"} level ${n}`, row ? at(n) : cross, row ? cross : at(n), () => void send({ axis, action: "level", level: n }), `outline-${axis}-level-${n}`),
      );
    }
    const clip = document.createElement("div");
    clip.className = "clip";
    clip.style.cssText = row ? `left:0;right:0;top:${corner}px;bottom:0` : `top:0;bottom:0;left:${corner}px;right:0`;
    const indexes = [...heads.keys()];
    const [lo, hi] = [Math.min(...indexes), Math.max(...indexes)];
    const name = (i) => (row ? String(i + 1) : colLabel(i));
    for (const g of list) {
      if (g.to < lo - 1 || g.from > hi + 1) continue;
      let [a, b] = [Infinity, -Infinity];
      if (!g.collapsed) {
        for (const [i, r] of heads) {
          if (i < g.from || i > g.to) continue;
          a = Math.min(a, r[0]);
          b = Math.max(b, r[1]);
        }
      }
      const head = g.summary == null ? null : heads.get(g.summary);
      const line = at(g.level) + 6;
      if (b > a) {
        const bar = document.createElement("i");
        const end = head ? (g.summary > g.to ? Math.max(b, (head[0] + head[1]) / 2 - 6) : b) : b;
        const start = head && g.summary < g.from ? Math.min(a, (head[0] + head[1]) / 2 + 6) : a + 2;
        const len = Math.max(0, end - start);
        bar.style.cssText = row
          ? `left:${line}px;top:${start - corner}px;height:${len}px;width:5px;border-left-width:1px;${g.summary > g.to ? "border-top-width:1px" : "border-bottom-width:1px"}`
          : `top:${line}px;left:${start - corner}px;width:${len}px;height:5px;border-top-width:1px;${g.summary > g.to ? "border-left-width:1px" : "border-right-width:1px"}`;
        clip.append(bar);
      }
      if (head) {
        const mid = (head[0] + head[1]) / 2 - 6 - corner;
        const what = `${row ? "rows" : "columns"} ${name(g.from)} to ${name(g.to)}`;
        const btn = button(
          g.collapsed ? "+" : "\u2212",
          `${g.collapsed ? "Show" : "Hide"} detail: ${what}`,
          row ? at(g.level) : mid,
          row ? mid : at(g.level),
          () => void send({ axis, action: g.collapsed ? "expand" : "collapse", level: g.level, from: g.from, to: g.to }),
          `outline-${axis}-${name(g.summary)}-${g.level}`,
        );
        btn.setAttribute("aria-expanded", String(!g.collapsed));
        clip.append(btn);
      }
    }
    pane_.replaceChildren(...parts, clip);
    return thick;
  }

  function draw() {
    const any = data.rows.length || data.cols.length;
    const rowHeads = any ? [...sr.querySelectorAll(".xg-hdr-row .xg-hd")] : [];
    const colHeads = any ? [...sr.querySelectorAll(".xg-hdr-col .xg-hd")] : [];
    if (!any || !rowHeads.length || !colHeads.length) {
      // No groups, or the headings are switched off (Excel hides the outline with them too).
      for (const axis of ["row", "col"]) {
        panes[axis]?.remove();
        panes[axis] = null;
      }
      reserve(0, 0);
      drawn = "";
      return;
    }
    const box = v.getBoundingClientRect();
    const spans = (heads, from, to, base) =>
      new Map(
        heads.map((h) => {
          const r = h.getBoundingClientRect();
          return [Number(h.dataset.index), [Math.round(r[from] - base), Math.round(r[to] - base)]];
        }),
      );
    const rows = spans(rowHeads, "top", "bottom", box.top);
    const cols = spans(colHeads, "left", "right", box.left);
    const corner = [rowHeads[0].getBoundingClientRect(), colHeads[0].getBoundingClientRect()];
    const [cornerW, cornerH] = [Math.round(corner[0].right - box.left), Math.round(corner[1].bottom - box.top)];
    const sig = JSON.stringify([asked, Math.round(box.width), Math.round(box.height), cornerW, cornerH, [...rows], [...cols]]);
    if (sig === drawn) return;
    drawn = sig;
    let [w, h] = [0, 0];
    if (data.rows.length) w = drawAxis("row", data.rows, rows, box, cornerH, box.height);
    else {
      panes.row?.remove();
      panes.row = null;
    }
    if (data.cols.length) h = drawAxis("col", data.cols, cols, box, cornerW, box.width);
    else {
      panes.col?.remove();
      panes.col = null;
    }
    reserve(w, h);
  }

  async function refresh() {
    const d = el.document;
    if (!d || el._readonly !== false) return;
    const want = [sheet(), d._nxMutGen | 0, gen].join();
    if (want !== asked && !asking) {
      asking = true;
      try {
        const res = await readOutline(d);
        if (el.document !== d) return schedule();
        data = { rows: res.rows || [], cols: res.cols || [] };
        asked = want;
        drawn = "";
      } catch (e) {
        // The document was closed or replaced meanwhile: its answer is no longer wanted.
        if (el.document === d && !d._disposed) throw e;
        return;
      } finally {
        asking = false;
      }
      schedule();
      return;
    }
    if (panes.row || panes.col || data.rows.length || data.cols.length) draw();
  }
  const schedule = () => {
    if (raf || editing()) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      void refresh().catch(report);
    });
  };

  const inner = el.shellAction.bind(el);
  el.shellAction = async (op, arg) => {
    if (op === "cmd" && (arg === "data.group" || arg === "data.ungroup") && el._readonly === false && !editing()) {
      if (el._nxGridSel) await el._nxGridSel.settled();
      // In a PivotTable the same keys group its dates, as in Excel.
      if (sr.querySelector(".xg-root")?.dataset.pivotState) return el.shellAction("cmd", arg.replace("data.", "pivot."));
      if (await groupCells(el, arg)) return { ui: null };
    }
    if (op !== "cmd") return inner(op, arg);
    try {
      return await inner(op, arg);
    } catch (e) {
      if (!/^data\.(group|ungroup|show-detail|hide-detail|clear-outline)$/.test(arg)) throw e;
      await alertBox(el, "Outline", cleanMessage(e));
      return { ui: null };
    } finally {
      gen++;
      schedule();
    }
  };
  // Undo and Redo by keyboard go straight to the engine.
  sr.addEventListener("keyup", (e) => {
    if (e.ctrlKey || e.metaKey || e.key === "Control" || e.key === "Meta") {
      gen++;
      schedule();
    }
  });
  el.addEventListener("nitro-edit", schedule);
  mo = new MutationObserver(schedule);
  if (el._r) mo.observe(el._r, { childList: true, subtree: true, attributes: true, attributeFilter: ["style"] });
  schedule();
}
