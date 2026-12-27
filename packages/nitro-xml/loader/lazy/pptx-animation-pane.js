// SPDX-License-Identifier: MIT
// PowerPoint's Animation Pane (Animations > Advanced Animation > Animation Pane): the current slide's effects in play
// order, numbered by the click that plays them. A click on a row picks that effect and selects its shape; each row sets
// how its effect starts; the arrows, Alt+Up/Down or a drag move the picked effect in the order; Delete or Remove takes it
// off. Every change is one engine command naming the row (`animations.<id>={"index":n,...}`), so one undo step.
// Lazy; never on the eager budget.

const mk = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};

/** What a shape without a name is called in the pane. */
const KIND = { shape: "Shape", text: "Text Box", picture: "Picture", image: "Picture", group: "Group", connector: "Connector", table: "Table", chart: "Chart", video: "Video", audio: "Audio" };
const CLASS = { entr: "Entrance", emph: "Emphasis", exit: "Exit" };
export const STARTS = [
  ["click", "On Click"],
  ["with", "With Previous"],
  ["after", "After Previous"],
];
/** A row's name: the shape's own, else its kind; an effect on part of a shape says so. */
export const rowName = (fx) => (fx.part ? "Part of a shape" : fx.name || KIND[fx.type] || "Object");
/** The row's accessible label: place, name, effect, class and start. */
export const rowLabel = (fx) =>
  `${fx.index + 1}. ${rowName(fx)}: ${fx.label} (${CLASS[fx.class] || "Custom"}), ${(STARTS.find((s) => s[0] === fx.start) || [0, fx.start])[1]}`;

/** The current slide's effects in play order: `{ schema: 1, slide, effects: [{ index, id, name, type, class, effect, label, start, step, selected, part, ... }] }`. */
export async function readAnimations(el) {
  const d = el._d;
  if (!d) return { schema: 1, slide: 0, effects: [] };
  d._events && d._events.flushNow && d._events.flushNow();
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "pptx-animations", arg: "" }));
  return JSON.parse(msg.result);
}

/** The engine command for a row edit: `animations.<id>={"index":n,...}`. */
export const rowCommand = (id, index, extra) => `animations.${id}=${JSON.stringify({ index, ...(extra || {}) })}`;

/**
 * Mount the pane into an <aside>. `send(op, arg)` is the ribbon's action path (so the slide and the chrome stay in
 * step); `edit` is false in read-only mode, where the pane only lists and selects.
 */
export function mountAnimationPane({ pane, el, edit, root, send, signal }) {
  pane.innerHTML =
    '<div class="sp-head"><strong>Animation Pane</strong><span class="sp-gap"></span>' +
    '<button type="button" class="cm-x" aria-label="Close the Animation Pane">×</button></div>' +
    '<div class="sp-bar"></div><ol class="sp-list ap-list" aria-label="Effects on this slide, in play order"></ol>';
  const list = pane.querySelector(".ap-list");
  const bar = pane.querySelector(".sp-bar");
  const fail = (e) => el._emitError && el._emitError(e);
  let effects = [];
  let cur = -1;
  let lastSig = "";
  let seq = 0;
  let dragFrom = -1;
  const show = (open) => {
    if (pane.hidden === !open) return;
    pane.hidden = !open;
    root && root.dispatchEvent(new CustomEvent("nitro-animation-pane", { detail: { open } }));
  };
  pane.querySelector(".cm-x").addEventListener("click", () => show(false));

  async function act(fn, focusAt) {
    try {
      await fn();
    } catch (e) {
      fail(e);
    }
    await refresh(true);
    if (focusAt != null) focusRow(focusAt);
  }
  const cmd = (id, index, extra) => send("cmd", rowCommand(id, index, extra));
  const move = (from, to) => {
    if (from < 0 || to < 0 || to >= effects.length || from === to) return;
    cur = to;
    void act(() => cmd("reorder", from, { to }), to);
  };
  const remove = (at) => {
    if (at < 0 || at >= effects.length) return;
    cur = Math.min(at, effects.length - 2);
    void act(() => cmd("remove", at), cur);
  };

  const button = (text, aria, onClick, cls) => {
    const b = mk("button", cls || "cm-b", text);
    b.type = "button";
    b.setAttribute("aria-label", aria);
    b.title = aria;
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      onClick(e);
    });
    return b;
  };
  let upBtn = null;
  let downBtn = null;
  let removeBtn = null;
  if (edit) {
    upBtn = button("▲", "Move the picked effect earlier", () => move(cur, cur - 1), "cm-b sp-z");
    downBtn = button("▼", "Move the picked effect later", () => move(cur, cur + 1), "cm-b sp-z");
    removeBtn = button("Remove", "Remove the picked effect", () => remove(cur));
    bar.append(upBtn, downBtn, removeBtn);
  }
  const syncBar = () => {
    if (!edit) return;
    upBtn.disabled = cur <= 0;
    downBtn.disabled = cur < 0 || cur >= effects.length - 1;
    removeBtn.disabled = cur < 0;
  };

  function focusRow(at) {
    const row = list.children[at];
    const b = row && row.querySelector(".ap-pick");
    b && b.focus();
  }
  function pick(fx) {
    cur = fx.index;
    if (fx.id) void act(() => send("select", fx.id), fx.index);
    else render();
  }

  function render() {
    list.replaceChildren();
    if (cur >= effects.length) cur = effects.length - 1;
    if (!effects.length) list.append(mk("li", "cm-empty", "No animations on this slide"));
    let lastStep = -1;
    for (const fx of effects) {
      const row = mk("li", "sp-row ap-row" + (fx.index === cur ? " sp-on" : fx.selected ? " ap-sel" : ""));
      row.dataset.index = String(fx.index);
      // The click that plays it: shown on the row that starts it, as PowerPoint numbers them.
      const first = fx.step !== lastStep;
      lastStep = fx.step;
      row.append(mk("span", "ap-step", first && (fx.start === "click" || fx.index === 0) ? String(fx.step) : ""));
      row.append(Object.assign(mk("span", `ap-cls ap-${CLASS[fx.class] ? fx.class : "custom"}`), { title: CLASS[fx.class] || "Custom" }));
      const name = mk("button", "sp-name ap-pick");
      name.type = "button";
      name.append(mk("span", "ap-name", rowName(fx)), mk("span", "ap-fx", fx.label));
      name.setAttribute("aria-label", rowLabel(fx));
      name.setAttribute("aria-pressed", String(fx.index === cur));
      name.addEventListener("click", () => pick(fx));
      name.addEventListener("keydown", (e) => {
        // The pane's keys are not slide shortcuts (Delete would remove the selected shape).
        e.stopPropagation();
        const k = e.key;
        if (k === "ArrowUp" || k === "ArrowDown") {
          e.preventDefault();
          const to = fx.index + (k === "ArrowUp" ? -1 : 1);
          if (e.altKey && edit) return void ((cur = fx.index), move(fx.index, to));
          if (to >= 0 && to < effects.length) focusRow(to);
        } else if ((k === "Delete" || k === "Backspace") && edit) {
          e.preventDefault();
          remove(fx.index);
        }
      });
      row.append(name);
      if (edit) {
        const start = mk("select", "ap-start");
        start.setAttribute("aria-label", `Start of effect ${fx.index + 1}`);
        for (const [v, l] of STARTS) start.append(Object.assign(mk("option", null, l), { value: v, selected: v === fx.start }));
        if (fx.part) start.disabled = true;
        start.addEventListener("keydown", (e) => e.stopPropagation());
        start.addEventListener("change", () => {
          cur = fx.index;
          void act(() => cmd("start", fx.index, { value: start.value }), fx.index);
        });
        row.append(start);
        row.draggable = true;
        row.addEventListener("dragstart", (e) => {
          dragFrom = fx.index;
          e.dataTransfer && (e.dataTransfer.effectAllowed = "move");
          e.dataTransfer && e.dataTransfer.setData("text/plain", String(fx.index));
        });
        row.addEventListener("dragover", (e) => {
          if (dragFrom < 0) return;
          e.preventDefault();
          row.classList.add("ap-drop");
        });
        row.addEventListener("dragleave", () => row.classList.remove("ap-drop"));
        row.addEventListener("drop", (e) => {
          e.preventDefault();
          row.classList.remove("ap-drop");
          const from = dragFrom;
          dragFrom = -1;
          move(from, fx.index);
        });
        row.addEventListener("dragend", () => (dragFrom = -1));
      }
      list.append(row);
    }
    syncBar();
  }

  async function refresh(force) {
    const mine = ++seq;
    let data;
    try {
      data = await readAnimations(el);
    } catch (e) {
      return fail(e);
    }
    if (mine !== seq) return;
    const sig = JSON.stringify(data);
    if (!force && sig === lastSig) return;
    // Another slide: nothing picked.
    if (lastSig && JSON.parse(lastSig).slide !== data.slide) cur = -1;
    lastSig = sig;
    effects = data.effects || [];
    render();
  }

  // The ribbon syncs on every chrome change; a burst of them reads the slide's effects once.
  let queued = false;
  const sync = () => {
    if (pane.hidden || queued) return;
    queued = true;
    setTimeout(() => {
      queued = false;
      void refresh();
    }, 30);
  };
  el.addEventListener("nitro-load", () => void refresh(true), { signal });
  void refresh(true);
  return { refresh, sync, show, pane, move, remove };
}
