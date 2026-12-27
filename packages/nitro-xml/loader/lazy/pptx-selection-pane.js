// SPDX-License-Identifier: MIT
// PowerPoint's Selection Pane (Home > Arrange > Selection Pane): every shape on the slide, front to back. A click
// selects a shape, the eye hides or shows it (`p:cNvPr/@hidden`), a double-click or F2 renames it, Show All / Hide
// All act on the whole slide, and the arrows bring the selected shape forward or send it backward. Every change is one
// engine command, so one undo step. Lazy; never on the eager budget.

const mk = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};
const EYE =
  '<svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path d="M1 8s2.6-4.5 7-4.5S15 8 15 8s-2.6 4.5-7 4.5S1 8 1 8z" fill="none" stroke="currentColor"/><circle cx="8" cy="8" r="2" fill="currentColor"/></svg>';
const EYE_OFF =
  '<svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path d="M1 8s2.6-4.5 7-4.5S15 8 15 8s-2.6 4.5-7 4.5S1 8 1 8z" fill="none" stroke="currentColor" opacity=".45"/><path d="M2.5 13.5l11-11" stroke="currentColor"/></svg>';

/** What a shape without a name is called in the pane. */
const KIND = { shape: "Shape", text: "Text Box", picture: "Picture", image: "Picture", group: "Group", connector: "Connector", table: "Table", chart: "Chart", smartArt: "SmartArt", video: "Video", audio: "Audio" };
const label = (s) => s.name || KIND[s.type] || "Object";

/** The current slide's shapes, front to back: `{ schema: 1, slide, shapes: [{ id, name, type, hidden, selected }] }`. */
export async function readShapes(el) {
  const d = el._d;
  if (!d) return { schema: 1, slide: 0, shapes: [] };
  d._events && d._events.flushNow && d._events.flushNow();
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "pptx-shapes", arg: "" }));
  return JSON.parse(msg.result);
}

/**
 * Mount the pane into an <aside>. `send(op, arg)` is the ribbon's action path (so the slide and the chrome stay in
 * step); `edit` is false in read-only mode, where the pane only lists and selects.
 */
export function mountSelectionPane({ pane, el, edit, root, send, signal }) {
  pane.innerHTML =
    '<div class="sp-head"><strong>Selection</strong><span class="sp-gap"></span>' +
    '<button type="button" class="cm-x" aria-label="Close the Selection Pane">×</button></div>' +
    '<div class="sp-bar"></div><ul class="sp-list" role="list" aria-label="Shapes on this slide, front to back"></ul>';
  const list = pane.querySelector(".sp-list");
  const bar = pane.querySelector(".sp-bar");
  const fail = (e) => el._emitError && el._emitError(e);
  let shapes = [];
  let lastSig = "";
  let seq = 0;
  let renaming = null;
  const show = (open) => {
    if (pane.hidden === !open) return;
    pane.hidden = !open;
    root && root.dispatchEvent(new CustomEvent("nitro-selection-pane", { detail: { open } }));
  };
  pane.querySelector(".cm-x").addEventListener("click", () => show(false));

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
  async function act(fn) {
    try {
      await fn();
    } catch (e) {
      fail(e);
    }
    await refresh(true);
  }
  const cmd = (id, args) => send("cmd", args === undefined ? id : `${id}=${JSON.stringify(args)}`);
  if (edit) {
    bar.append(
      button("Show All", "Show every shape on this slide", () => act(() => cmd("home.shape-visibility", { all: true, hidden: false }))),
      button("Hide All", "Hide every shape on this slide", () => act(() => cmd("home.shape-visibility", { all: true, hidden: true }))),
      button("▲", "Bring the selected shape forward", () => act(() => cmd("home.bring-forward")), "cm-b sp-z"),
      button("▼", "Send the selected shape backward", () => act(() => cmd("home.send-backward")), "cm-b sp-z"),
    );
  }

  function rename(s, name) {
    if (!edit || renaming) return;
    const input = mk("input", "sp-in");
    input.value = s.name || "";
    input.setAttribute("aria-label", `Rename ${label(s)}`);
    renaming = input;
    let done = false;
    const finish = async (keep) => {
      if (done) return;
      done = true;
      renaming = null;
      const v = input.value.trim();
      if (keep && v && v !== s.name) await act(() => cmd("home.shape-rename", { id: s.id, name: v }));
      else render();
    };
    input.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter") (e.preventDefault(), void finish(true));
      else if (e.key === "Escape") (e.preventDefault(), void finish(false));
    });
    // Keystrokes in the box are not slide shortcuts (Delete would remove the selected shape).
    for (const t of ["keyup", "keypress", "beforeinput", "input", "paste", "copy", "cut"]) input.addEventListener(t, (e) => e.stopPropagation());
    input.addEventListener("blur", () => void finish(true));
    name.replaceWith(input);
    input.focus();
    input.select();
  }

  function render() {
    if (renaming) return;
    list.replaceChildren();
    if (!shapes.length) list.append(mk("li", "cm-empty", "No shapes on this slide"));
    for (const s of shapes) {
      const row = mk("li", "sp-row" + (s.selected ? " sp-on" : "") + (s.hidden ? " sp-off" : ""));
      row.dataset.id = s.id;
      const name = mk("button", "sp-name", label(s));
      name.type = "button";
      name.setAttribute("aria-pressed", String(!!s.selected));
      name.setAttribute("aria-label", `${label(s)}${s.hidden ? " (hidden)" : ""}: select`);
      name.addEventListener("click", () => void act(() => send("select", s.id)));
      name.addEventListener("dblclick", () => rename(s, name));
      name.addEventListener("keydown", (e) => {
        if (e.key === "F2") (e.preventDefault(), e.stopPropagation(), rename(s, name));
      });
      row.append(name);
      if (edit) {
        const eye = button("", `${s.hidden ? "Show" : "Hide"} ${label(s)}`, () => act(() => cmd("home.shape-visibility", { ids: [s.id], hidden: !s.hidden })), "sp-eye");
        eye.innerHTML = s.hidden ? EYE_OFF : EYE;
        eye.setAttribute("aria-pressed", String(!s.hidden));
        row.append(eye);
      }
      list.append(row);
    }
  }

  async function refresh(force) {
    const mine = ++seq;
    let data;
    try {
      data = await readShapes(el);
    } catch (e) {
      return fail(e);
    }
    if (mine !== seq) return;
    const sig = JSON.stringify(data);
    if (!force && sig === lastSig) return;
    lastSig = sig;
    shapes = data.shapes || [];
    render();
  }

  // The ribbon syncs on every chrome change; a burst of them reads the slide's shapes once.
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
  return { refresh, sync, show, pane };
}
