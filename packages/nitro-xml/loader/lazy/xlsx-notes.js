// SPDX-License-Identifier: MIT
// Excel notes (legacy comments), lazy: off the eager budget. The engine owns the notes (`xlsx-notes` read op, the
// `setNote` / `deleteNote` / `showNote` / `showAllNotes` edit commands); this file draws the pieces: the yellow box
// beside a noted cell on hover or keyboard selection, the permanent boxes of notes shown with Show Note, and the
// inline editor of New Note / Edit Note (Shift+F2). The red corner mark is the grid's own `.xg-cm`.
// Reads ride the read-only `cell-text` worker channel: they neither mark the document dirty nor force a repaint.
import { edited, focusGrid, runEdit } from "./xlsx-dialog-kit.js";
import { frameOf } from "./frame-scope.js";

const STYLE = `
.nx-note{position:absolute;z-index:8;display:none;box-sizing:border-box;max-width:260px;min-width:96px;padding:4px 6px;background:var(--nx-note-bg,#ffffe1);color:var(--nx-note-ink,#222);border:1px solid var(--nx-note-border,#7f7f7f);box-shadow:var(--nx-elev-2,2px 2px 4px rgba(0,0,0,.25));font:12px/1.35 Tahoma,var(--nx-font-sans,system-ui,sans-serif);pointer-events:none;white-space:pre-wrap;overflow-wrap:anywhere}
.nx-note b{display:block}
.nx-note-edit{position:absolute;z-index:9;box-sizing:border-box;width:200px;height:96px;min-width:96px;min-height:48px;margin:0;padding:4px 6px;background:var(--nx-note-bg,#ffffe1);color:var(--nx-note-ink,#222);border:1px solid var(--nx-note-border,#7f7f7f);box-shadow:var(--nx-elev-2,2px 2px 4px rgba(0,0,0,.25));font:12px/1.35 Tahoma,var(--nx-font-sans,system-ui,sans-serif);resize:both;outline:2px solid var(--nx-accent,#107c41);outline-offset:-1px}
`;

const REF = /^([A-Z]+)(\d+)$/;

/** `{row, col}` of an A1 reference, or null. */
const parseRef = (ref) => {
  const m = REF.exec(ref);
  if (!m) return null;
  let col = 0;
  for (const ch of m[1]) col = col * 26 + (ch.charCodeAt(0) - 64);
  return { row: Number(m[2]) - 1, col: col - 1 };
};
const a1 = (row, col) => {
  let s = "";
  for (let n = col + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s + (row + 1);
};

export function attach(el) {
  if (el._nxNoteUi) {
    el._nxNoteDoc();
    return;
  }
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v || el.localName !== "nitro-xlsx") return;
  el._nxNoteUi = 1;
  const ac = new AbortController();
  const listen = (t, type, fn, opts) => t.addEventListener(type, fn, { ...(opts || {}), signal: ac.signal });
  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const tip = document.createElement("div");
  tip.className = "nx-note";
  tip.setAttribute("role", "tooltip");
  tip.dataset.testid = "note-tip";
  tip.dataset.nxUi = "";
  v.appendChild(tip);
  /** Notes shown for good (Show Note), by "row,col". */
  const shown = new Map();

  const editable = () => el.readonly === false && !!el._d;
  const fail = (code, e) =>
    el.dispatchEvent(new CustomEvent("nitro-error", { detail: { code, message: String((e && e.message) || e) }, bubbles: true, composed: true }));
  const editingCell = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const sheetOf = () => {
    const d = el._d;
    return d && d._position ? d._position.sheet : undefined;
  };

  /** A read-only shell op on the `cell-text` channel; resolves to its parsed JSON. */
  const ask = async (op, arg = "") => {
    const d = el._d;
    if (!d) throw new Error("notes: no document");
    d._events && d._events.flushNow && d._events.flushNow();
    let raw;
    if (d.handle) raw = d.handle.shellAction(op, arg);
    else raw = (await d._request("cell-text", () => d._worker.postMessage({ type: "cell-text", va: op, arg }))).result;
    return JSON.parse(raw);
  };

  // ---- the notes of the active sheet, re-read after anything that may have changed them ----
  let gen = 0;
  let cache = null;
  let loading = null;
  const keyNow = () => `${gen}:${sheetOf()}`;
  const load = () => {
    const key = keyNow();
    if (cache && cache.key === key) return Promise.resolve(cache);
    if (loading && loading.key === key) return loading.promise;
    const promise = ask("xlsx-notes").then((r) => {
      const c = { key, sheet: r.sheet, notes: r.notes, byCell: new Map(r.notes.map((n) => [`${n.row},${n.col}`, n])) };
      if (keyNow() === key) {
        cache = c;
        // What a screen reader says for a noted cell (sr-xlsx.js).
        el._nxNoteTexts = new Map(r.notes.map((n) => [a1(n.row, n.col), n.text]));
        // Cells whose mark is a comment, not a note (the cell menu offers other rows for them).
        el._nxCommentCells = new Set(r.notes.filter((n) => n.threaded).map((n) => a1(n.row, n.col)));
      }
      return c;
    });
    loading = { key, promise };
    const clear = () => {
      if (loading && loading.promise === promise) loading = null;
    };
    promise.then(clear, clear);
    return promise;
  };

  // ---- drawing ----
  const rectOf = (n) => {
    const r = n.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? r : null;
  };
  const activeBox = () => {
    for (const s of [".nx-sel-active", ".xg-active", ".xg-outline:not([hidden])"]) {
      const n = sr.querySelector(s);
      const r = n && rectOf(n);
      if (r) return r;
    }
    return null;
  };
  const cellAtPoint = (x, y) => {
    const hit = sr.elementsFromPoint(x, y).find((n) => n.dataset && /^cell-/.test(n.dataset.testid || ""));
    return hit ? parseRef(hit.dataset.testid.slice(5)) : null;
  };
  const cellEl = (row, col) => sr.querySelector(`[data-testid="cell-${a1(row, col)}"]`);

  /** Author in bold on the first line, then the text. A threaded comment's shadow note is marked as one. */
  const fill = (box, n) => {
    box.textContent = "";
    let head = n.threaded ? "Threaded comment" : n.author ? `${n.author}:` : "";
    let body = n.text;
    if (!n.threaded && n.author && body.startsWith(`${n.author}:`)) body = body.slice(n.author.length + 1).replace(/^\n/, "");
    if (head) {
      const b = document.createElement("b");
      b.textContent = head;
      box.appendChild(b);
    }
    box.appendChild(document.createTextNode(body));
  };
  const putBeside = (box, rect) => {
    const vr = v.getBoundingClientRect();
    box.style.display = "block";
    box.style.left = "0px";
    box.style.top = "0px";
    const w = box.offsetWidth;
    const h = box.offsetHeight;
    let left = rect.right - vr.left + 6;
    if (left + w > vr.width) left = Math.max(0, rect.left - vr.left - w - 6);
    let top = rect.top - vr.top - 4;
    if (top + h > vr.height) top = Math.max(0, vr.height - h);
    box.style.left = `${Math.round(left)}px`;
    box.style.top = `${Math.round(Math.max(0, top))}px`;
  };
  const hideAll = () => {
    tip.style.display = "none";
    for (const b of shown.values()) b.remove();
    shown.clear();
  };

  let hovered = null; // { row, col } under the pointer
  let seq = 0;
  const place = async () => {
    const mine = ++seq;
    if (!el._d || !sr.querySelector(".xg-cm")) {
      hideAll();
      if (el._nxNoteTexts && el._nxNoteTexts.size) el._nxNoteTexts = new Map();
      return;
    }
    let c;
    try {
      c = await load();
    } catch (e) {
      fail("notes_read", e);
      return;
    }
    if (mine !== seq) return;
    const keep = new Set();
    for (const n of c.notes) {
      if (!n.visible) continue;
      const cell = cellEl(n.row, n.col);
      const rect = cell && rectOf(cell);
      if (!rect) continue;
      const key = `${n.row},${n.col}`;
      keep.add(key);
      let box = shown.get(key);
      if (!box) {
        box = document.createElement("div");
        box.className = "nx-note";
        box.setAttribute("role", "note");
        box.dataset.testid = `note-shown-${a1(n.row, n.col)}`;
        box.dataset.nxUi = "";
        v.appendChild(box);
        shown.set(key, box);
      }
      fill(box, n);
      putBeside(box, rect);
    }
    for (const [key, box] of shown) {
      if (keep.has(key)) continue;
      box.remove();
      shown.delete(key);
    }
    // The transient box: the noted cell under the pointer, else the active cell.
    tip.style.display = "none";
    if (editingCell() || ed) return;
    const box = activeBox();
    const candidates = [hovered, box && cellAtPoint(box.left + 3, box.top + 3)];
    for (const at of candidates) {
      const n = at && c.byCell.get(`${at.row},${at.col}`);
      const cell = n && cellEl(n.row, n.col);
      const rect = cell && cell.querySelector(".xg-cm") && rectOf(cell);
      if (!rect || keep.has(`${n.row},${n.col}`)) continue;
      // The open comments pane shows the conversation: a box over the numbers beside the cell would only repeat it.
      if (n.threaded && frameOf(el)?.querySelector(".cm-pane:not([hidden])")) continue;
      fill(tip, n);
      putBeside(tip, rect);
      break;
    }
  };
  let raf = 0;
  const schedule = () => {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      void place().catch((e) => fail("notes_place", e));
    });
  };

  // ---- hover ----
  let pointerAt = null;
  listen(v, "pointermove", (e) => {
    pointerAt = [e.clientX, e.clientY];
    if (hoverRaf) return;
    hoverRaf = requestAnimationFrame(() => {
      hoverRaf = 0;
      const at = pointerAt && cellAtPoint(pointerAt[0], pointerAt[1]);
      if (at && hovered && at.row === hovered.row && at.col === hovered.col) return;
      if (!at && !hovered) return;
      hovered = at;
      schedule();
    });
  });
  let hoverRaf = 0;
  listen(v, "pointerleave", () => {
    pointerAt = null;
    if (!hovered) return;
    hovered = null;
    schedule();
  });
  listen(v, "keyup", schedule);
  listen(v, "pointerup", schedule);
  listen(v, "wheel", schedule, { passive: true });

  // ---- the inline editor ----
  let ed = null;
  const authorName = () => {
    const a = el.reviewAuthor;
    return a === undefined || a === null || a === "" ? "Author" : String(a);
  };
  const closeEditor = (refocus) => {
    const cur = ed;
    if (!cur) return null;
    ed = null;
    cur.ta.remove();
    if (refocus) focusGrid(el);
    return cur;
  };
  /** Escape or a click away: a new note holding only its author line is discarded; an unchanged note is left alone. */
  const commit = async (refocus) => {
    const cur = closeEditor(refocus);
    if (!cur) return;
    const text = cur.ta.value.replace(/\r\n?/g, "\n");
    const bare = !text.trim() || (cur.author && text.trim() === `${cur.author}:`);
    const at = { sheet: cur.sheet, row: cur.row, col: cur.col };
    try {
      if (!cur.existing) {
        if (bare) return;
        await runEdit(el, { command: "setNote", ...at, text, author: cur.author });
      } else if (text === cur.original) {
        return;
      } else {
        // Clearing every character keeps an empty note, as Excel does; Delete Note is the explicit way to remove one.
        await runEdit(el, { command: "setNote", ...at, text });
      }
    } catch (e) {
      // A refused note (too long, a character a file cannot hold, ...) changed nothing: say why.
      el._emitError(e);
      return;
    } finally {
      gen++;
      schedule();
    }
    edited(el);
  };
  const openEditor = async () => {
    if (ed) return void ed.ta.focus();
    if (!editable() || editingCell()) return;
    const where = await ask("host-dv-get");
    const c = await load();
    const existing = c.byCell.get(`${where.row},${where.col}`) || null;
    const author = existing ? existing.author : authorName();
    // A comment is not a note: Edit Note on one answers it in the comments pane.
    if (existing && existing.threaded) return void (await el.shellAction("cmd", "review.new-comment"));
    const ta = document.createElement("textarea");
    ta.className = "nx-note-edit";
    ta.dataset.testid = "note-editor";
    ta.dataset.nxUi = "";
    ta.setAttribute("aria-label", `Note for ${a1(where.row, where.col)}`);
    ta.spellcheck = false;
    const original = existing ? existing.text : `${author}:\n`;
    ta.value = original;
    hideAll();
    v.appendChild(ta);
    ed = { ta, existing: !!existing, original, author, sheet: where.sheet, row: where.row, col: where.col };
    const cell = cellEl(where.row, where.col);
    const rect = (cell && rectOf(cell)) || activeBox();
    if (rect) {
      const vr = v.getBoundingClientRect();
      ta.style.left = `${Math.round(Math.max(0, rect.right - vr.left + 6))}px`;
      ta.style.top = `${Math.round(Math.max(0, rect.top - vr.top - 4))}px`;
    }
    ta.focus({ preventScroll: true });
    ta.setSelectionRange(original.length, original.length);
    // Keys typed here are the note's: the grid, the ribbon and the shortcut table never see them.
    ta.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key !== "Escape") return;
      e.preventDefault();
      void commit(true);
    });
    ta.addEventListener("blur", () => void commit(false));
  };
  // A click on the grid while the editor is open commits it first, even when the grid keeps focus where it is.
  listen(
    v,
    "pointerdown",
    (e) => {
      if (ed && !e.composedPath().includes(ed.ta)) void commit(false);
    },
    { capture: true },
  );
  // Shift+F2 inserts or edits the active cell's note (Excel).
  listen(
    sr,
    "keydown",
    (e) => {
      if (e.key !== "F2" || !e.shiftKey || e.ctrlKey || e.altKey || e.metaKey) return;
      if (!editable() || editingCell() || (ed && e.composedPath().includes(ed.ta))) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      void openEditor().catch((err) => el._emitError(err));
    },
    { capture: true },
  );

  // ---- changes that may touch the notes ----
  let wrapped = null;
  const wrapDoc = (d) => {
    if (!d || wrapped === d) return;
    wrapped = d;
    const changed = () => {
      gen++;
      schedule();
    };
    // Another module's wrapper (an own property) is called through; otherwise the class method is looked up on every call,
    // not captured: the edit pipeline patches the prototype after the first tick (wp.js) and must stay in charge.
    const through = (name) =>
      Object.prototype.hasOwnProperty.call(d, name) ? d[name].bind(d) : (...a) => Object.getPrototypeOf(d)[name].apply(d, a);
    if (typeof d.applyEdit === "function") {
      const next = through("applyEdit");
      d.applyEdit = async (...a) => {
        try {
          return await next(...a);
        } finally {
          changed();
        }
      };
    }
    if (typeof d.editorKey === "function") {
      const next = through("editorKey");
      d.editorKey = async (ev, mac) => {
        try {
          return await next(ev, mac);
        } finally {
          // Plain typing never touches a note; Ctrl/Cmd chords (Undo, Redo, Insert/Delete cells) can.
          if (ev && (ev.ctrlKey || ev.metaKey || ev.ctrl || ev.meta)) gen++;
          schedule();
        }
      };
    }
  };
  const origShell = el.shellAction.bind(el);
  el.shellAction = async (op, arg) => {
    if (op === "cmd" && (arg === "review.new-note" || arg === "review.edit-note") && editable()) {
      await openEditor().catch((e) => el._emitError(e));
      return {};
    }
    try {
      return await origShell(op, arg);
    } finally {
      if (op === "cmd" || String(op).startsWith("xlsx-edit")) gen++;
      schedule();
    }
  };

  const mo = new MutationObserver(schedule);
  const watch = () => {
    if (el._r) mo.observe(el._r, { childList: true, subtree: true, attributes: true, attributeFilter: ["style", "class", "hidden"] });
    const layer = v.querySelector(".nx-sel-layer");
    if (layer) mo.observe(layer, { childList: true, subtree: true, attributes: true, attributeFilter: ["style", "class"] });
  };
  watch();
  wrapDoc(el.document);
  schedule();

  el._nxNoteDetach = () => {
    ac.abort();
    mo.disconnect();
    if (raf) cancelAnimationFrame(raf);
    if (hoverRaf) cancelAnimationFrame(hoverRaf);
    el.shellAction = origShell;
    closeEditor(false);
    hideAll();
    tip.remove();
    st.remove();
    el._nxNoteUi = 0;
  };
  // A document swap (reload, mode switch) re-attaches through ha.js: rewrap on the new document.
  el._nxNoteDoc = () => {
    wrapDoc(el.document);
    cache = null;
    gen++;
    schedule();
  };
}
