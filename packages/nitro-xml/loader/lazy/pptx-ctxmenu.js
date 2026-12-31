// SPDX-License-Identifier: MIT
// PowerPoint right-click / Shift+F10 / Menu-key context menus on the slide (#557), lazy: off the eager budget.
// A shape menu (Cut, Copy, Paste, Edit Text, Group, Ungroup, Bring to Front, Send to Back, Duplicate, Delete, each with its
// shortcut), an empty-slide menu (Paste, Layout) and, while text is edited, a text menu (Cut, Copy, Paste on the text). Rows
// that need something the engine does not have are left out rather than shown dead: Font and Paragraph (no such dialogs yet).
// Format Shape opens the ribbon's Format Shape pane where there is one. Every row sends the same `cmd` id as its ribbon button and is disabled when the chrome
// control for that id is. A right-click on a shape that is not selected selects it first, as a left click would; on a
// selected shape it keeps the selection (several shapes stay selected). A right-click inside the shape whose text is edited
// opens the text menu and leaves the caret and the selection alone; one anywhere else leaves the edit and opens that menu.
import { fromFrame } from "./frame-scope.js";
import { openMenu, menuOpen } from "./ctxmenu.js";
import { markEdited } from "./ribbon/dirty.js";

export function attach(el) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el._nxPptxCtx) return;
  el._nxPptxCtx = 1;
  const editingText = () => !!(el._nxPptxEditing && el._nxPptxEditing());
  const inChrome = (e) => fromFrame(e) || e.composedPath().some((n) => n.classList && n.classList.contains("chrome"));
  const refocus = () => (el._nxpTa || v).focus({ preventScroll: true });
  const fail = (err) => el._emitError(err);
  const selected = () => [...sr.querySelectorAll(".pptx-sel")];
  /** What kind of shape an outline marks (`text`, `shape`, `group`, `media`, ...), from the painted element it outlines. */
  const kindOf = (outline) => {
    const target = sr.querySelector(`[data-element-id="${CSS.escape(outline.dataset.for)}"]`);
    return target ? target.dataset.pptxKind : "";
  };

  // The chrome the engine answered the last `freshChrome` with: the rows read the commands' enabled state from it, not
  // from the page's strip, which another answer's patch may have replaced (or `applyChromePatch` dropped as older).
  let answered = null;
  const control = (id) => {
    const sel = `[data-a="cmd"][data-g="${id}"]`;
    return (answered && answered.querySelector(sel)) || (el._ch && el._ch.querySelector(sel));
  };
  const cmd = (label, id, shortcut) => {
    const c = control(id);
    return {
      label,
      id,
      shortcut,
      disabled: !c || c.disabled || c.getAttribute("aria-disabled") === "true",
      run: async () => {
        el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
        await el.shellAction("cmd", id);
        el._tick();
        markEdited(el);
      },
    };
  };
  /** Cut / Copy / Paste on the text being edited: the browser's own clipboard commands on the input proxy, which
   * the same handlers as Ctrl+X / C / V answer (the selection, not the whole shape). Paste reads the system clipboard. */
  const textRow = (label, name, shortcut) => ({
    label,
    id: `text.${name}`,
    shortcut,
    run: async () => {
      if (name === "paste") {
        let text;
        try {
          text = await navigator.clipboard.readText();
        } catch (err) {
          return void (await import("./clipboard-denied.js")).report(el, err, "paste");
        }
        if (text && el._nxpPaste) await el._nxpPaste(text);
        return;
      }
      refocus();
      if (!document.execCommand(name)) throw new Error(`The browser refused ${label} on the text`);
    },
  });
  const items = (kind) => {
    if (kind === "text") return [textRow("Cut", "cut", "Ctrl+X"), textRow("Copy", "copy", "Ctrl+C"), textRow("Paste", "paste", "Ctrl+V")];
    if (kind === "slide") return [cmd("Paste", "home.paste", "Ctrl+V"), "-", cmd("Layout", "home.layout")];
    const sel = selected();
    const kinds = sel.map(kindOf);
    const edit = sel.length === 1 && (kinds[0] === "text" || kinds[0] === "shape") && !!el._nxPptxInserted;
    return [
      cmd("Cut", "home.cut", "Ctrl+X"),
      cmd("Copy", "home.copy", "Ctrl+C"),
      cmd("Paste", "home.paste", "Ctrl+V"),
      ...(edit ? ["-", { label: "Edit Text", id: "text.edit", run: () => el._nxPptxInserted(true) }] : []),
      ...(sel.length > 1 || kinds.includes("group") ? ["-"] : []),
      ...(sel.length > 1 ? [cmd("Group", "home.group", "Ctrl+G")] : []),
      ...(kinds.includes("group") ? [cmd("Ungroup", "home.ungroup", "Ctrl+Shift+G")] : []),
      "-",
      cmd("Bring to Front", "home.bring-to-front"),
      cmd("Send to Back", "home.send-to-back"),
      "-",
      cmd("Duplicate", "home.duplicate", "Ctrl+D"),
      cmd("Delete", "home.delete", "Del"),
      ...(el._nxFormatPane ? ["-", { label: kinds.every((k) => k === "image" || k === "media") ? "Format Picture" : "Format Shape", id: "format.pane", run: () => el._nxFormatPane() }] : []),
    ];
  };
  /** The chrome strip carries each command's enabled state for the current selection, and the rows read it. A tick that
   * returns early can leave the chrome of the selection just made in a frame still being painted (or already dropped as
   * older by `applyChromePatch`), so ask the engine for the whole chrome now and read the rows from its answer. */
  const freshChrome = async () => {
    const r = await el.shellAction("ui", "full");
    const t = document.createElement("template");
    t.innerHTML = (r && r.h) || "";
    answered = t.content.childNodes.length ? t.content : null;
  };
  const open = (x, y) => {
    const kind = editingText() ? "text" : selected().length > 0 ? "shape" : "slide";
    const label = { text: "Text", shape: "Shape", slide: "Slide" }[kind];
    openMenu({ root: sr, x, y, label, area: kind === "text" ? "shape" : kind, items: items(kind), fallback: refocus, onError: fail });
  };

  /** Shift+F10 / Menu key: at the selected shape, else the top-left of the slide. */
  function openAtSelection() {
    const box = (selected()[0] || sr.querySelector("[aria-roledescription=slide]") || v).getBoundingClientRect();
    freshChrome().then(() => open(box.left + 8, box.top + 8)).catch(fail);
  }

  /** Select what is under the pointer as a left click would, and wait until the engine has painted the result. */
  async function selectUnder(e) {
    const init = { bubbles: true, composed: true, clientX: e.clientX, clientY: e.clientY, button: 0, pointerId: 1, pointerType: "mouse", isPrimary: true };
    const target = e.composedPath()[0];
    target.dispatchEvent(new PointerEvent("pointerdown", { ...init, buttons: 1 }));
    target.dispatchEvent(new PointerEvent("pointerup", { ...init, button: 2, buttons: 0 }));
    el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
    await el._d.tick();
    // The shape menu acts on the shape: a right-click on its text leaves edit (the caret layer treats the press as a click).
    if (el._nxPptxEdit) el._nxPptxEdit(false);
  }

  /** Whether a viewport point is inside the outline of the shape whose text is being edited. */
  const inEditedShape = (x, y) =>
    selected().some((s) => {
      const r = s.getBoundingClientRect();
      return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
    });

  el.addEventListener("contextmenu", (e) => {
    if (e.defaultPrevented || el.getAttribute("contextmenu") === "browser" || !e.composedPath().includes(v) || inChrome(e) || !el.document) return;
    // Text being edited: the menu for it, never the browser's. A right-click outside the edited shape is the other shape's or the slide's.
    const here = editingText() && (e.button !== 2 || inEditedShape(e.clientX, e.clientY));
    e.preventDefault();
    if (e.button !== 2) {
      if (!menuOpen(sr)) openAtSelection();
      return;
    }
    if (here) return void open(e.clientX, e.clientY);
    const keep = !editingText() && e.composedPath().some((n) => n.classList && n.classList.contains("pptx-sel"));
    const { clientX: x, clientY: y } = e;
    (keep ? Promise.resolve() : selectUnder(e)).then(freshChrome).then(() => open(x, y)).catch(fail);
  });
  el.addEventListener(
    "keydown",
    (e) => {
      const key = e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey);
      if (!key || e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented || el.getAttribute("contextmenu") === "browser" || inChrome(e) || !el.document) return;
      if (e.composedPath().some((n) => n.getAttribute && n.getAttribute("role") === "menu")) return;
      e.preventDefault();
      e.stopPropagation();
      openAtSelection();
    },
    true,
  );
}
