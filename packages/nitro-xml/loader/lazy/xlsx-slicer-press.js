// SPDX-License-Identifier: MIT
/**
 * Slicers under the pointer and the keyboard (#1466). A press on a button filters: alone, with Ctrl (or while Multi-Select
 * is on) added to what is pressed, with Shift from the last one. The caption bar and the edges are the engine's, which
 * selects, moves and resizes a slicer as it does a chart. The engine says which buttons a press leaves on; the filter is
 * then one `setSlicerItems` edit, or a filter of the view where the file can't be edited.
 */
import { undoKey } from "./undo-key.js";

const part = (n, cls) => n && n.closest && n.closest(cls);

/** `getPivots()`, `getSlicers()` and the `nitro-pivot-change` event. */
function hostApi(el, sr) {
  const read = async (op, arg) => {
    if (!el._d) throw Object.assign(new Error("no workbook is loaded"), { name: "NitroError", code: "no_document" });
    const r = await el.shellAction(op, arg);
    return typeof r === "string" ? JSON.parse(r) : r;
  };
  el.getPivots = () => read("xlsx-pivot-list", "");
  el.getSlicers = () => read("xlsx-slicer", JSON.stringify({ do: "list" }));
  // The grid carries a number for each sheet whose PivotTables changed: every way to change one, undo included, moves it.
  let was = new Map();
  let doc = el._d;
  const parse = (text) => new Map((text || "").split(",").filter(Boolean).map((p) => p.split(":")));
  const look = () => {
    const root = sr.querySelector(".xg-root");
    if (!root) return;
    if (el._d !== doc) {
      // Another file: nothing of it has changed yet.
      doc = el._d;
      was = new Map();
    }
    const now = parse(root.dataset.pivots);
    const sheets = [...new Set([...was.keys(), ...now.keys()])].filter((k) => was.get(k) !== now.get(k)).map(Number);
    was = now;
    if (sheets.length) el.dispatchEvent(new CustomEvent("nitro-pivot-change", { detail: { sheets }, bubbles: true, composed: true }));
  };
  new MutationObserver(look).observe(sr, { subtree: true, attributes: true, attributeFilter: ["data-pivots"] });
}

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxSlicerPress) return;
  el._nxSlicerPress = 1;
  const fail = (e) => {
    if (!/disposed/.test(String(e && e.message))) el._emitError(e);
  };
  /** What of a slicer is at the pointer: its button, its tool, its list or the box itself. */
  const at = (e) => {
    for (const n of sr.elementsFromPoint(e.clientX, e.clientY)) {
      const box = part(n, ".xg-slicer");
      if (box) return { box, name: box.dataset.slicer, item: part(n, ".xg-sl-item"), tool: part(n, ".xg-sl-tool"), list: part(n, ".xg-sl-list"), grip: part(n, ".xg-grip") };
      if (part(n, ".xg-chart,.nx,dialog,[role=menu]")) return null;
    }
    return null;
  };
  const ask = async (spec) => {
    const answer = JSON.parse(await raw(spec));
    el._tick();
    return answer;
  };
  const raw = async (spec) => {
    const r = await el.shellAction("xlsx-slicer", JSON.stringify(spec));
    return typeof r === "string" ? r : JSON.stringify(r);
  };
  // Presses are taken one after the other: the second of two quick ones starts from what the first left on.
  let queue = Promise.resolve();
  const act = (spec) => {
    queue = queue.then(() => step(spec)).catch(fail);
    return queue;
  };
  const last = new Map();
  async function step(spec) {
    if (sr.querySelector(".xfb-editing")) await el.shellAction("formula-commit");
    const r = await ask(spec);
    if (!("items" in r) || r.same) return;
    if (el._readonly) {
      if (!r.table) {
        // The report behind it can only be worked out again where the file can be edited.
        const { alertBox } = await import("./xlsx-names.js");
        return alertBox(el, "Slicer", "This slicer filters a PivotTable. Turn on editing to use it.");
      }
      const values = (r.items || []).filter((t) => t !== "");
      const what = r.items ? { values, blank: r.items.includes("") } : { clear: true };
      await el.shellAction("view-filter", JSON.stringify({ command: "applyTableFilter", ...r.table, ...what }));
      el._tick();
      return;
    }
    const { runEdit, edited } = await import("./xlsx-dialog-kit.js");
    const edit = { command: "setSlicerItems", name: spec.name, items: r.items };
    if (r.pivot) {
      const { tell } = await import("./xlsx-pivot-tools.js");
      await tell(el, edit);
      return;
    }
    await runEdit(el, edit);
    edited(el);
  }
  el._nxSlicer = act;
  hostApi(el, sr);

  const press = (name, i, e) => {
    const from = e.shiftKey && last.has(name) ? last.get(name) : undefined;
    if (from === undefined) last.set(name, i);
    return act({ do: "press", name, at: i, from, add: e.ctrlKey || e.metaKey });
  };
  const tool = (hit) => {
    if (hit.tool.getAttribute("aria-disabled") !== "true") void act({ do: hit.tool.dataset.act, name: hit.name });
  };
  const take = (e) => {
    e.preventDefault();
    e.stopImmediatePropagation();
  };
  let held = false;
  sr.addEventListener(
    "pointerdown",
    (e) => {
      held = false;
      if (e.button !== 0) return;
      const hit = at(e);
      if (!hit || hit.grip) return;
      const list = hit.list;
      if (list && !hit.item) {
        // The list's own scroll bar.
        const r = list.getBoundingClientRect();
        if (e.clientX >= r.left + list.clientWidth && list.scrollHeight > list.clientHeight) {
          held = true;
          e.stopImmediatePropagation();
        }
        return;
      }
      if (!hit.item && !hit.tool) return;
      held = true;
      take(e);
      if (hit.tool) return tool(hit);
      list.focus({ preventScroll: true });
      mark(list, Number(hit.item.dataset.i));
      void press(hit.name, Number(hit.item.dataset.i), e);
    },
    true,
  );
  for (const type of ["pointerup", "mousedown", "mouseup", "click", "dblclick"]) {
    sr.addEventListener(
      type,
      (e) => {
        if (held && at(e)) e.stopImmediatePropagation();
      },
      true,
    );
  }
  // The wheel scrolls a list that has more buttons than it shows, and the sheet everywhere else.
  sr.addEventListener(
    "wheel",
    (e) => {
      if (e.ctrlKey || !e.deltaY) return;
      const list = at(e)?.list;
      if (!list || list.scrollHeight <= list.clientHeight) return;
      take(e);
      list.scrollTop += e.deltaMode === 1 ? e.deltaY * 28 : e.deltaMode === 2 ? e.deltaY * list.clientHeight : e.deltaY;
    },
    { capture: true, passive: false },
  );
  // Only the buttons near the ones in view are there: the engine paints the next ones as the list moves.
  let sent = 0;
  sr.addEventListener(
    "scroll",
    (e) => {
      const list = e.target;
      if (!part(list, ".xg-sl-list") || sent) return;
      sent = requestAnimationFrame(() => {
        sent = 0;
        const name = part(list, ".xg-slicer")?.dataset.slicer;
        if (name) ask({ do: "scroll", name, to: Math.round(list.scrollTop) }).catch(fail);
      });
    },
    true,
  );

  // ---- keyboard: the list is one stop; the arrows move in it, Space presses ----
  const mark = (list, i) => {
    list._nxAt = i;
    for (const n of list.querySelectorAll(".xg-sl-item")) n.classList.toggle("xg-sl-at", Number(n.dataset.i) === i);
  };
  sr.addEventListener(
    "keydown",
    (e) => {
      const list = part(e.composedPath()[0], ".xg-sl-list");
      const box = part(list, ".xg-slicer") || sr.querySelector(".xg-slicer.xg-obj-sel");
      if (!box || sr.querySelector(".xfb-editing")) return;
      const name = box.dataset.slicer;
      if (e.altKey && !e.ctrlKey && !e.metaKey && /^Key[SC]$/.test(e.code)) {
        take(e);
        return void act({ do: e.code === "KeyS" ? "multi" : "clear", name });
      }
      if (!list || e.altKey) return;
      if (undoKey(el, e, queue)) return e.stopImmediatePropagation();
      if (e.key === "Delete" && !e.ctrlKey && !e.metaKey && !e.shiftKey && el._readonly === false) {
        // The slicer pressed last is the selected one: Delete takes it away, as with the focus on the sheet.
        take(e);
        queue = queue
          .then(async () => {
            const { edited, focusGrid, runEdit } = await import("./xlsx-dialog-kit.js");
            await runEdit(el, { command: "deleteSlicer", name });
            edited(el);
            focusGrid(el);
          })
          .catch(fail);
        return;
      }
      const all = [...list.querySelectorAll(".xg-sl-item")];
      if (!all.length) return;
      const total = Number(all[0].getAttribute("aria-setsize"));
      const wide = all.filter((n) => n.style.top === all[0].style.top).length || 1;
      const now = list._nxAt ?? -1;
      const to = { ArrowDown: now < 0 ? 0 : now + wide, ArrowUp: now - wide, ArrowRight: now + 1, ArrowLeft: now - 1, Home: 0, End: total - 1 }[e.key];
      if (e.key === " " || e.key === "Enter") {
        take(e);
        if (now >= 0) void press(name, now, e);
      } else if (e.key === "Escape") {
        take(e);
        (el._nxpTa || v).focus({ preventScroll: true });
      } else if (to !== undefined && !e.ctrlKey && !e.metaKey) {
        take(e);
        const next = Math.max(0, Math.min(total - 1, to));
        const step = parseFloat(all[0].style.height) + 2;
        const top = Math.floor(next / wide) * step;
        if (top < list.scrollTop) list.scrollTop = top;
        else if (top + step > list.scrollTop + list.clientHeight) list.scrollTop = top + step - list.clientHeight;
        mark(list, next);
      }
    },
    true,
  );
}
