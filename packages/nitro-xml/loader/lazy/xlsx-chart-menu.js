// SPDX-License-Identifier: MIT
// xlsx chart editing menu (#606), lazy: off the eager budget. Right-click (or Shift+F10 / the Menu key) on the
// selected chart opens a menu with Change to Column / Bar / Line / Pie Chart (Chart Design has every type), Select Data… (the source range),
// Edit Title… and Delete Chart. The type changes and the delete are the engine's `chart.type-*` / `chart.delete`
// commands; Select Data and Edit Title ask for the text in the grid's modal and send `setChartRange` /
// `setChartTitle` with the chart's id, which the engine validates (a refusal surfaces as a coded `error` event).
// What the menu offers comes from the engine (`ui.chart`: id, type, source range, title), never from the DOM.
import { fromFrame } from "./frame-scope.js";
import { openMenu, menuOpen } from "./ctxmenu.js";
import { markEdited } from "./ribbon/dirty.js";

const KINDS = [
  ["column", "Column"],
  ["bar", "Bar"],
  ["line", "Line"],
  ["pie", "Pie"],
];
const FRAMES = 120;

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxChartMenu) return;
  el._nxChartMenu = 1;
  const fail = (err) => el._emitError(err);
  const refocus = () => (el._nxpTa || v).focus({ preventScroll: true });
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const inChrome = (e) => fromFrame(e) || e.composedPath().some((n) => n.classList && n.classList.contains("chrome"));
  const frame = () => new Promise((r) => requestAnimationFrame(r));
  const selectedEl = () => sr.querySelector(":is(.xg-chart,.xg-slicer).xg-obj-sel");

  /** The engine's view of the selected chart, once the selection has reached it (a right-press selects asynchronously). */
  async function chartInfo() {
    for (let i = 0; i < FRAMES; i++) {
      if (selectedEl()) {
        const ui = (await el.shellAction("ui")).ui;
        if (ui && ui.chart) return ui.chart;
      }
      await frame();
    }
    return null;
  }

  async function edit(command, args) {
    await el.document.applyEdit(JSON.stringify({ command, ...args }));
    el._tick();
    markEdited(el);
  }
  async function cmd(id) {
    await el.shellAction("cmd", id);
    markEdited(el);
  }

  /** Ask for one line of text; `null` when cancelled. */
  function ask(title, label, value, testid, maxLength) {
    if (!el._nxModal) throw new Error(`${title} needs the editing dialogs, which are not loaded`);
    let input;
    return el._nxModal(
      title,
      () => {
        const f = document.createElement("label");
        f.className = "nx-cs-body";
        f.append(document.createTextNode(label));
        input = document.createElement("input");
        input.type = "text";
        input.value = value;
        if (maxLength) input.maxLength = maxLength;
        input.dataset.testid = testid;
        input.setAttribute("aria-label", title);
        f.appendChild(input);
        return f;
      },
      [["OK", () => input.value, true], ["Cancel", null]],
      "dialog",
    );
  }

  function items(chart) {
    return [
      ...KINDS.map(([kind, name]) => ({
        label: `Change to ${name} Chart`,
        id: `chart-type-${kind}`,
        disabled: chart.kind === kind,
        run: () => cmd(`chart.type-${kind}`),
      })),
      "-",
      {
        label: "Select Data…",
        id: "chart-select-data",
        run: async () => {
          const range = await ask("Select Data", "Chart data range:", chart.range || "", "chart-range-input");
          if (range === null || range.trim() === (chart.range || "")) return;
          await edit("setChartRange", { sheet: chart.sheet, id: chart.id, range: range.trim() });
        },
      },
      {
        label: "Edit Title…",
        id: "chart-edit-title",
        run: async () => {
          const title = await ask("Chart Title", "Title (empty removes it):", chart.title || "", "chart-title-input", 255);
          if (title === null || title === (chart.title || "")) return;
          await edit("setChartTitle", { sheet: chart.sheet, id: chart.id, title });
        },
      },
      "-",
      { label: "Delete Chart", id: "chart-delete", run: () => cmd("chart.delete") },
    ];
  }

  /** A slicer has a menu of its own (`xlsx-slicer.js`). */
  async function openSlicer(x, y) {
    const { menuItems, stateOf } = await import("./xlsx-slicer.js");
    let now = null;
    for (let i = 0; i < FRAMES && !(now = stateOf(el)); i++) await frame();
    if (now) openMenu({ root: sr, x, y, label: "Slicer", items: menuItems(now, (id) => el.shellAction("cmd", id)), fallback: refocus, onError: fail });
  }

  async function open(x, y, slicer = selectedEl()?.classList.contains("xg-slicer")) {
    if (slicer) return openSlicer(x, y);
    const chart = await chartInfo();
    if (!chart) throw new Error("The chart under the pointer could not be selected, so its menu cannot open.");
    openMenu({ root: sr, x, y, label: "Chart", items: items(chart), fallback: refocus, onError: fail });
  }

  el.addEventListener(
    "contextmenu",
    (e) => {
      if (e.defaultPrevented || el.getAttribute("contextmenu") === "browser" || !e.composedPath().includes(v) || inChrome(e) || editing()) return;
      // The selection layer sits above the drawings, so the target is never the chart: hit-test by its box.
      const onChart = [...sr.querySelectorAll(".xg-chart,.xg-slicer")].findLast((c) => {
        const r = c.getBoundingClientRect();
        return e.clientX >= r.left && e.clientX < r.right && e.clientY >= r.top && e.clientY < r.bottom;
      });
      if (!onChart && !(e.button !== 2 && selectedEl())) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (menuOpen(sr)) return;
      const box = e.button === 2 ? null : selectedEl().getBoundingClientRect();
      open(box ? box.left + 8 : e.clientX, box ? box.top + 8 : e.clientY, (onChart || selectedEl()).classList.contains("xg-slicer")).catch(fail);
    },
    true,
  );
  el.addEventListener(
    "keydown",
    (e) => {
      const key = e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey);
      if (!key || e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented || el.getAttribute("contextmenu") === "browser" || inChrome(e) || editing() || !selectedEl()) return;
      if (e.composedPath().some((n) => n.getAttribute && n.getAttribute("role") === "menu")) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      const box = selectedEl().getBoundingClientRect();
      open(box.left + 8, box.top + 8).catch(fail);
    },
    true,
  );
}
