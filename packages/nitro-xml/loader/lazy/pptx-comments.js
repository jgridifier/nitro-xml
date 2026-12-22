// SPDX-License-Identifier: MIT
// PowerPoint comments (#1432): Review > Comments (New Comment, Delete, Previous / Next, the pane), the markers on
// the slide and the host API (getComments / addComment / replyComment / editComment / resolveComment /
// deleteComment). Lazy; never on the eager budget. Reading works read-only; every change is one engine command,
// so one undo step, saved as modern comments (ppt/comments/modernComment_*.xml) that PowerPoint opens.
// The author is the element's `reviewAuthor` property (as on <nitro-docx>), "Author" when the host set none.

const nitroError = (code, message, from) =>
  Object.assign(new Error(message), from, { name: "NitroError", code: (from && from.code) || code });

const author = (el) => (typeof el.reviewAuthor === "string" && el.reviewAuthor.trim()) || "Author";

/** Every slide's threads, in slide order: `{ schema: 1, comments: [{ slide, id, author, ..., replies }] }`. */
async function readThreads(el) {
  const d = el._d;
  if (!d) throw nitroError("no_document", "comments need a loaded presentation");
  try {
    d._events && d._events.flushNow && d._events.flushNow();
    const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "pptx-comments", arg: "" }));
    return JSON.parse(msg.result);
  } catch (e) {
    throw nitroError("open_failed", e && e.message ? e.message : String(e), e);
  }
}

function notify(el, action, id, extra) {
  el.dispatchEvent(new CustomEvent("nitro-comment-change", { detail: { action, id, ...extra }, bubbles: true, composed: true }));
}

/** One engine command (`review.comment-*`): one undo step. Rejects with the engine's refusal code. */
async function run(el, id, args, send) {
  if (!el._d) throw nitroError("no_document", "comments need a loaded presentation");
  if (el._readonly) throw nitroError("read_only", "comments cannot be changed in read-only mode");
  const arg = `${id}=${JSON.stringify({ author: author(el), ...args })}`;
  try {
    await (send ? send("cmd", arg) : el.shellAction("cmd", arg));
  } catch (e) {
    throw nitroError("edit_failed", e && e.message ? e.message : String(e), e);
  }
  el._tick && el._tick();
}

const needText = (text, who) => {
  if (typeof text !== "string" || !text.trim()) throw nitroError("bad_argument", `${who}: text must be a non-empty string`);
};
const needId = (id, who) => {
  if (typeof id !== "string" || !id) throw nitroError("bad_argument", `${who}: id must be a non-empty string`);
};
const find = (list, id) => {
  for (const c of list) {
    if (c.id === id) return c;
    for (const r of c.replies || []) if (r.id === id) return { ...r, slide: c.slide, parentId: c.id };
  }
  return null;
};

async function addComment(el, opts) {
  const o = opts || {};
  needText(o.text, "addComment");
  const before = new Set((await readThreads(el)).comments.map((c) => c.id));
  if (Number.isInteger(o.slide)) await el.shellAction("sheet", String(o.slide));
  const at = Number.isFinite(o.x) && Number.isFinite(o.y) ? { x: o.x, y: o.y } : {};
  await run(el, "review.comment-new", { text: o.text, ...at });
  const added = (await readThreads(el)).comments.find((c) => !before.has(c.id)) || null;
  notify(el, "add", added && added.id);
  return added;
}

async function change(el, cmd, action, id, args, who) {
  needId(id, who);
  await run(el, cmd, { id, ...args });
  const list = (await readThreads(el)).comments;
  notify(el, action, id);
  return list;
}

/** Install the host API on a `<nitro-pptx>` after each load. */
export function attach(el) {
  // New Comment from the keyboard (Ctrl+Alt+M) or a bare `review.comment-new` opens a draft in the pane; the engine
  // command itself needs the text, which only the draft (or addComment) has.
  if (!el._pcmWrap) {
    el._pcmWrap = 1;
    const shell = el.shellAction.bind(el);
    el.shellAction = async (op, arg) => {
      if (op !== "cmd" || arg !== "review.comment-new" || el._readonly) return shell(op, arg);
      if (!el._pcmDraft) throw nitroError("unsupported", "New Comment needs the comments pane; call addComment({ text }) instead");
      await el._pcmDraft();
      return {};
    };
  }
  el.getComments = () => readThreads(el);
  el.addComment = (opts) => addComment(el, opts);
  el.replyComment = async (id, text) => {
    needText(text, "replyComment");
    const before = find((await readThreads(el)).comments, id);
    const n = before ? (before.replies || []).length : 0;
    const t = find(await change(el, "review.comment-reply", "reply", id, { text }, "replyComment"), id);
    return (t && t.replies && t.replies[n]) || null;
  };
  el.editComment = async (id, text) => {
    needText(text, "editComment");
    return find(await change(el, "review.comment-edit", "edit", id, { text }, "editComment"), id);
  };
  el.resolveComment = async (id, done = true) => {
    if (typeof done !== "boolean") throw nitroError("bad_argument", "resolveComment: done must be a boolean");
    return find(await change(el, "review.comment-resolve", done ? "resolve" : "reopen", id, { done }, "resolveComment"), id);
  };
  el.deleteComment = async (id) => void (await change(el, "review.comment-delete", "delete", id, {}, "deleteComment"));
}

/** What the comments pane (comments-pane.js) shows and changes on a deck. `send(op, arg)` is the ribbon's action path, so
 *  the rail and the chrome stay in step. */
export const paneSource = (el, send) => ({
  read: () => readThreads(el),
  author: () => author(el),
  add: (text) => run(el, "review.comment-new", { text }, send),
  reply: (id, text) => run(el, "review.comment-reply", { id, text }, send),
  edit: (id, text) => run(el, "review.comment-edit", { id, text }, send),
  resolve: (id, done) => run(el, "review.comment-resolve", { id, done }, send),
  remove: (id) => run(el, "review.comment-delete", { id }, send),
  go: (at) => send("sheet", String(at)),
  words: { none: "No comments on this slide", count: (at, n) => `Slide ${at + 1}: ${n}` },
});
