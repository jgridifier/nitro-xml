// SPDX-License-Identifier: MIT
// Excel comments (threaded, as opposed to notes): Review > Comments with its pane, Ctrl+Shift+F2, and the host API
// (getComments / addComment / replyComment / editComment / resolveComment / deleteComment). Lazy; never on the eager
// budget. Reading works read-only; every change is one engine command, so one undo step, saved as Excel's own
// conversation parts with the shadow note older versions show. The author is the element's `reviewAuthor` property,
// "Author" when the host set none.
import { edited, runEdit } from "./xlsx-dialog-kit.js";

const nitroError = (code, message, from) =>
  Object.assign(new Error(message), from, { name: "NitroError", code: (from && from.code) || code });
const author = (el) => (typeof el.reviewAuthor === "string" && el.reviewAuthor.trim()) || "Author";

/** A read-only shell op on the `cell-text` channel: it neither marks the document dirty nor forces a repaint. */
async function ask(el, op, arg = "") {
  const d = el._d;
  if (!d) throw nitroError("no_document", "comments need a loaded workbook");
  d._events && d._events.flushNow && d._events.flushNow();
  const raw = d.handle
    ? d.handle.shellAction(op, arg)
    : (await d._request("cell-text", () => d._worker.postMessage({ type: "cell-text", va: op, arg }))).result;
  return JSON.parse(raw);
}

/** Every sheet's threads, in sheet order, then row by row, and the active cell (`at`). */
async function readThreads(el) {
  try {
    return await ask(el, "xlsx-comments");
  } catch (e) {
    throw nitroError("open_failed", e && e.message ? e.message : String(e), e);
  }
}

async function run(el, spec) {
  if (!el._d) throw nitroError("no_document", "comments need a loaded workbook");
  if (el._readonly) throw nitroError("read_only", "comments cannot be changed in read-only mode");
  await runEdit(el, spec);
  edited(el);
}

const notify = (el, action, id) =>
  el.dispatchEvent(new CustomEvent("nitro-comment-change", { detail: { action, id }, bubbles: true, composed: true }));
const need = (v, what) => {
  if (typeof v !== "string" || !v.trim()) throw nitroError("bad_argument", `${what} must be a non-empty string`);
};
/** Zero-based `{row, col}` of `B7`. */
const parseRef = (ref) => {
  const m = /^\$?([A-Z]{1,3})\$?(\d+)$/i.exec(String(ref).trim());
  if (!m) throw nitroError("bad_argument", `addComment: ${ref} is not a cell`);
  let col = 0;
  for (const ch of m[1].toUpperCase()) col = col * 26 + (ch.charCodeAt(0) - 64);
  return { row: Number(m[2]) - 1, col: col - 1 };
};
const a1 = (row, col) => {
  let s = "";
  for (let n = col + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s + (row + 1);
};
const quoted = (name) => (/^[A-Za-z_][A-Za-z0-9_]*$/.test(name) ? name : `'${name.replace(/'/g, "''")}'`);

const find = (list, id) => {
  for (const c of list) {
    if (c.id === id) return c;
    for (const r of c.replies) if (r.id === id) return r;
  }
  return null;
};

export function attach(el) {
  if (el.localName !== "nitro-xlsx") return;
  if (!el._xcmOn) {
    el._xcmOn = 1;
    // New Comment opens a draft in the pane; only the draft (or addComment) has the text the engine needs.
    const shell = el.shellAction.bind(el);
    el.shellAction = async (op, arg) => {
      if (op !== "cmd" || arg !== "review.new-comment" || el._readonly) return shell(op, arg);
      if (!el._xcmDraft) throw nitroError("unsupported", "New Comment needs the comments pane; call addComment({ cell, text }) instead");
      await el._xcmDraft();
      return {};
    };
    // Ctrl+Shift+F2, Excel's shortcut. Not while a cell is being edited.
    el.shadowRoot.addEventListener(
      "keydown",
      (e) => {
        if (e.key !== "F2" || !e.shiftKey || !(e.ctrlKey || e.metaKey) || e.altKey || el._readonly) return;
        if (el.shadowRoot.querySelector(".xg-edit, .xfb-editing")) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        el.shellAction("cmd", "review.new-comment").catch((err) => el._emitError(err));
      },
      { capture: true },
    );
  }
  const change = async (action, spec, id) => {
    await run(el, spec);
    notify(el, action, id);
    return find((await readThreads(el)).comments, id);
  };
  el.getComments = async () => {
    const { schema, comments } = await readThreads(el);
    return { schema, comments };
  };
  el.addComment = async (opts) => {
    const o = opts || {};
    need(o.text, "addComment: text");
    const here = (await readThreads(el)).at;
    const at = o.cell == null ? here : parseRef(o.cell);
    const sheet = o.sheet == null ? here.sheet : o.sheet;
    await run(el, { command: "addComment", sheet, row: at.row, col: at.col, text: o.text, author: author(el) });
    const added = (await readThreads(el)).comments.find((c) => c.sheet === sheet && c.row === at.row && c.col === at.col) || null;
    notify(el, "add", added && added.id);
    return added;
  };
  el.replyComment = async (id, text) => {
    need(id, "replyComment: id");
    need(text, "replyComment: text");
    const t = await change("reply", { command: "replyToComment", parentId: id, text, author: author(el) }, id);
    return t && t.replies ? t.replies[t.replies.length - 1] || null : null;
  };
  el.editComment = async (id, text) => {
    need(id, "editComment: id");
    need(text, "editComment: text");
    return change("edit", { command: "editComment", id, text }, id);
  };
  el.resolveComment = async (id, done = true) => {
    need(id, "resolveComment: id");
    if (typeof done !== "boolean") throw nitroError("bad_argument", "resolveComment: done must be a boolean");
    return change(done ? "resolve" : "reopen", { command: "resolveComment", id, resolved: done }, id);
  };
  el.deleteComment = async (id) => {
    need(id, "deleteComment: id");
    await change("delete", { command: "deleteComment", id }, id);
  };
}

/** What the comments pane (comments-pane.js) shows and changes on a workbook: the threads of the active sheet. */
export const paneSource = (el) => {
  const act = async (action, spec, id) => {
    await run(el, spec);
    notify(el, action, id);
  };
  return {
    read: async () => {
      const r = await readThreads(el);
      return { ...r, comments: r.comments.map((c) => ({ ...c, slide: c.sheet })) };
    },
    author: () => author(el),
    /** New Comment is about the cell that is active when the draft opens. */
    target: async () => {
      const { at, comments } = await readThreads(el);
      const there = comments.find((c) => c.sheet === at.sheet && c.row === at.row && c.col === at.col);
      if (there) return { id: there.id };
      const cell = a1(at.row, at.col);
      const notes = await ask(el, "xlsx-notes", JSON.stringify({ sheet: at.sheet }));
      if (notes.notes.some((n) => n.row === at.row && n.col === at.col))
        throw nitroError("comment_note_here", `${cell} has a note. A cell holds a note or a comment: delete the note first.`);
      return { sheet: at.sheet, row: at.row, col: at.col, label: `Cell ${cell}` };
    },
    add: (text, t) => act("add", { command: "addComment", sheet: t.sheet, row: t.row, col: t.col, text, author: author(el) }, null),
    reply: (id, text) => act("reply", { command: "replyToComment", parentId: id, text, author: author(el) }, id),
    edit: (id, text) => act("edit", { command: "editComment", id, text }, id),
    resolve: (id, done) => act(done ? "resolve" : "reopen", { command: "resolveComment", id, resolved: done }, id),
    remove: (id) => act("delete", { command: "deleteComment", id }, id),
    label: (c) => `Cell ${c.cell}`,
    open: async (c) => {
      // A read-only viewer has no active cell to move: only its sheet is shown.
      if (el._readonly) return void (await el.shellAction("sheet", String(c.sheet)));
      const { goTo } = await import("./xlsx-names.js");
      await goTo(el, `${quoted(c.sheetName)}!${c.cell}`);
    },
    /** The comment of the active cell, or null. */
    here: ({ at, comments }) => {
      const c = comments.find((x) => x.sheet === at.sheet && x.row === at.row && x.col === at.col);
      return c ? c.id : null;
    },
    words: { none: "No comments on this sheet", count: (_at, n) => n },
  };
};
