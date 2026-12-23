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

/** Whether the buttons that are painted, `items` of `total`, reach over what the list shows from `top` on, `height` high. */
export function covered(items, total, top, height) {
  if (!items.length || items.length >= total) return true;
  const [a, b] = [items[0], items[items.length - 1]];
  return (Number(a.dataset.i) === 0 || a.offsetTop <= top) && (Number(b.dataset.i) === total - 1 || b.offsetTop + b.offsetHeight >= top + height);
}

/**
 * A frame draws the grid anew, slicers included, so what the page itself holds of a list goes with the old nodes: how far
 * it is scrolled, the button the arrows are on and the keyboard. This puts them on the new list of the same slicer.
 */
export function keepLists(root, active) {
  const views = new Map();
  let focused = null;
  let leaving = 0;
  const nameOf = (list) => part(list, ".xg-slicer")?.dataset.slicer;
  const view = (name) => views.get(name) || views.set(name, { top: 0, at: -1 }).get(name);
  const mark = (list) => {
    const { at } = view(nameOf(list));
    for (const n of list.querySelectorAll(".xg-sl-item")) n.classList.toggle("xg-sl-at", Number(n.dataset.i) === at);
  };
  root.addEventListener("focusin", (e) => {
    clearTimeout(leaving);
    const list = part(e.target, ".xg-sl-list");
    focused = list ? nameOf(list) : null;
  });
  // The list goes with the frame, or the person left it: a new list in the same turn says which.
  root.addEventListener("focusout", (e) => {
    clearTimeout(leaving);
    if (e.relatedTarget) focused = null;
    else leaving = setTimeout(() => (focused = null));
  });
  const restore = () => {
    if (!views.size && focused === null) return;
    for (const list of root.querySelectorAll(".xg-sl-list")) {
      const name = nameOf(list);
      const was = views.get(name);
      if (was && list.scrollTop !== was.top) list.scrollTop = was.top;
      if (was && was.at >= 0) mark(list);
      if (name === focused && !active()) {
        clearTimeout(leaving);
        list.focus({ preventScroll: true });
      }
    }
  };
  new MutationObserver(restore).observe(root, { childList: true });
  return { view, mark, nameOf, forget: () => views.clear() };
}

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxSlicerPress) return;
  el._nxSlicerPress = 1;
  const fail = (e) => {
    if (!/disposed/.test(String(e && e.message))) el._emitError(e);
  };
  const lists = keepLists(el._r || v, () => sr.activeElement);
  el.addEventListener("nitro-load", () => lists.forget());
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
  let ours = false;
  sr.addEventListener(
    "pointerdown",
    (e) => {
      held = ours = false;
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
      held = ours = true;
      take(e);
      // The list takes the keyboard, whatever of the slicer was pressed: Ctrl+Z, the arrows and Delete are about it.
      hit.box.querySelector(".xg-sl-list")?.focus({ preventScroll: true });
      if (hit.tool) return tool(hit);
      mark(list, Number(hit.item.dataset.i));
      void press(hit.name, Number(hit.item.dataset.i), e);
    },
    true,
  );
  for (const type of ["pointerup", "mousedown", "mouseup", "click", "dblclick"]) {
    sr.addEventListener(
      type,
      (e) => {
        if (!held || !at(e)) return;
        e.stopImmediatePropagation();
        // The focus is given by the press; the browser's own choice would be a button that the next frame replaces.
        if (ours && type === "mousedown") e.preventDefault();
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
  // Of a very long list only the buttons near the ones in view are there. The engine is told how far it is scrolled for
  // its next frame; one is asked for only when the list comes to buttons that are not painted.
  let sent = 0;
  sr.addEventListener(
    "scroll",
    (e) => {
      const list = part(e.target, ".xg-sl-list");
      const name = list && lists.nameOf(list);
      if (!name || !list.isConnected) return;
      const now = lists.view(name);
      const to = Math.round(list.scrollTop);
      if (to === Math.round(now.top)) return;
      now.top = list.scrollTop;
      if (sent) return;
      sent = requestAnimationFrame(() => {
        sent = 0;
        const shown = [...sr.querySelectorAll(".xg-sl-list")].find((n) => lists.nameOf(n) === name);
        if (!shown) return;
        const items = shown.querySelectorAll(".xg-sl-item");
        const spec = { do: "scroll", name, to: Math.round(now.top) };
        const whole = covered(items, Number(items[0]?.getAttribute("aria-setsize")), shown.scrollTop, shown.clientHeight);
        (whole ? raw(spec) : ask(spec)).catch(fail);
      });
    },
    true,
  );

  // ---- keyboard: the list is one stop; the arrows move in it, Space presses ----
  const mark = (list, i) => {
    lists.view(lists.nameOf(list)).at = i;
    lists.mark(list);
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
      const now = lists.view(name).at;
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
