// SPDX-License-Identifier: MIT
// Word's right-click / Shift+F10 / Menu-key menu on the page. Until now only a misspelled word had one (spell.js), and
// anywhere else the browser's own menu came up. Text: Cut, Copy, Paste, Paragraph…, Link… (Edit, Open and Remove on a link)
// and New Comment, with Insert, Delete, Merge Cells and Split Cells… first while the caret is in a table. A picture: Change
// Picture…, Crop, Alt Text…, Delete. Each row sends the ribbon's own command or opens the ribbon's own dialog, and is
// disabled when the engine says the command is. A right-click on the selection keeps it; anywhere else the caret goes there.
import { cmdReader } from "../cmd-state.js";
import { openMenu, menuOpen } from "../ctxmenu.js";
import { fromFrame } from "../frame-scope.js";

/**
 * @param {{ el: HTMLElement, act: (op: string, arg?: string) => Promise<unknown>, open: (dialog: string) => void,
 *   comment: () => void, fallback: () => void, refused: (label: string) => (e: unknown) => void, signal: AbortSignal }} o
 *   `open` opens a dialog of the ribbon by name; `refused` reports a command that the engine refused, as a ribbon press does
 */
export function attachWordMenu({ el, act, open, comment, fallback, refused, signal }) {
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v) return;
  const on = (type, fn, capture) => el.addEventListener(type, fn, { capture, signal });
  const fail = (e) => el._emitError(e);
  // The host rows (registerContextItem) join this menu instead of opening one of their own (ext-ui.js).
  el._nxWordMenu = true;
  signal.addEventListener("abort", () => (el._nxWordMenu = false));

  function rows(ch) {
    const state = cmdReader(ch);
    const cmd = (label, id, shortcut) => {
      const s = state(id);
      return { label, id, shortcut, disabled: s.has && s.dis, run: () => act("cmd", id).catch(refused(label)) };
    };
    const dialog = (label, id, name, shortcut) => ({ label, id, shortcut, run: () => open(name) });
    if (el._nxPicked)
      return [
        cmd("Change Picture…", "picture.change"),
        cmd("Crop", "picture.crop"),
        cmd("Reset Picture", "picture.reset"),
        dialog("Alt Text…", "format.alt-text", "alt"),
        "-",
        cmd("Delete", "picture.delete", "Del"),
      ];
    const picked = !!(el._nxSel && el._nxSel.text);
    const link = JSON.parse(ch.querySelector("[data-wlink]")?.dataset.wlink || "{}").href;
    return [
      { ...cmd("Cut", "home.cut", "Ctrl+X"), disabled: !picked },
      { ...cmd("Copy", "home.copy", "Ctrl+C"), disabled: !picked },
      cmd("Paste", "home.paste", "Ctrl+V"),
      "-",
      ...(el._nxInTable
        ? [
            {
              label: "Insert",
              id: "table-insert",
              sub: [
                cmd("Insert Columns to the Left", "tablelayout.col-left"),
                cmd("Insert Columns to the Right", "tablelayout.col-right"),
                cmd("Insert Rows Above", "tablelayout.row-above"),
                cmd("Insert Rows Below", "tablelayout.row-below"),
              ],
            },
            {
              label: "Delete",
              id: "table-delete",
              sub: [
                cmd("Delete Columns", "tablelayout.delete-column"),
                cmd("Delete Rows", "tablelayout.delete-row"),
                cmd("Delete Table", "tablelayout.delete-table"),
              ],
            },
            cmd("Merge Cells", "tablelayout.merge"),
            dialog("Split Cells…", "tablelayout.split", "split"),
            "-",
          ]
        : []),
      dialog("Paragraph…", "home.paragraph", "paragraph"),
      "-",
      ...(link
        ? [
            dialog("Edit Link…", "link-edit", "word:link", "Ctrl+K"),
            { ...cmd("Remove Link", 'insert.link={"remove":true}'), disabled: false },
          ]
        : [dialog("Link…", "link-insert", "word:link", "Ctrl+K")]),
      { label: "New Comment", id: "review.new-comment", run: comment },
    ];
  }

  /** The commands' state for the caret as it is now: the page's strip can still be that of the last place. */
  async function show(x, y) {
    const r = await el.shellAction("ui", "full");
    const t = document.createElement("template");
    t.innerHTML = (r && r.h) || "";
    const ch = t.content.childNodes.length ? t.content : el._ch;
    openMenu({ root: sr, x, y, label: el._nxPicked ? "Picture" : el._nxInTable ? "Table" : "Text", area: el._nxPicked ? "" : "text", items: rows(ch), fallback, onError: fail });
  }

  /** Shift+F10 / Menu key: under the caret, or at the top of the page when it is out of view. */
  function atCaret() {
    const bar = sr.querySelector(".nxc");
    const box = bar && bar.getClientRects().length ? bar.getBoundingClientRect() : v.getBoundingClientRect();
    show(box.left, Math.min(box.bottom, v.getBoundingClientRect().bottom) + 2).catch(fail);
  }
  const off = (e) => e.defaultPrevented || el.getAttribute("contextmenu") === "browser" || !el.document || !el._nxCaretAt || fromFrame(e);

  on("contextmenu", (e) => {
    if (off(e) || !e.composedPath().includes(v)) return;
    e.preventDefault();
    if (e.button !== 2) {
      // The keyboard's own contextmenu event, after the key handler below already opened the menu, is not asked twice.
      if (!menuOpen(sr)) atCaret();
      return;
    }
    const { clientX: x, clientY: y } = e;
    el._nxCaretAt(x, y, e)
      .then((there) => there && show(x, y))
      .catch(fail);
  });
  on(
    "keydown",
    (e) => {
      if (!(e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) || e.ctrlKey || e.altKey || e.metaKey || off(e)) return;
      if (e.composedPath().some((n) => n.getAttribute && n.getAttribute("role") === "menu")) return;
      e.preventDefault();
      e.stopPropagation();
      atCaret();
    },
    true,
  );
}
