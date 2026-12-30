// SPDX-License-Identifier: MIT
// Word comments (docx): the comments pane, Previous/Next Comment, New Comment (Ctrl+Alt+M) and the
// host API (getComments / addComment / replyComment / resolveComment / deleteComment).
// Lazy; never on the eager budget. Reads work read-only; every edit is one engine command, so
// one undo step. Author colours come from the engine (the same palette as tracked changes).

const nitroError = (code, message, from) =>
  Object.assign(new Error(message), from, { name: "NitroError", code: (from && from.code) || code });

const SEL_ARG = "_nxSelectionArg";

/** Threads in document order: `{ schema: 1, comments: [...] }`. Never marks the document dirty. */
async function readThreads(el) {
  const d = el.document;
  if (!d) throw nitroError("no_document", "comments need a loaded document");
  try {
    d._events && d._events.flushNow && d._events.flushNow();
    const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "comments", arg: "" }));
    return JSON.parse(msg.result);
  } catch (e) {
    throw nitroError("open_failed", e && e.message ? e.message : String(e), e);
  }
}

function notify(el, action, id, extra) {
  el.dispatchEvent(
    new CustomEvent("nitro-comment-change", { detail: { action, id, ...extra }, bubbles: true, composed: true }),
  );
}

/** One engine edit; rejects with the engine's NitroError code. */
async function runOp(el, payload) {
  if (!el.document) throw nitroError("no_document", "comments need a loaded document");
  if (el._readonly) throw nitroError("read_only", "comments cannot be changed in read-only mode");
  let out;
  try {
    out = await el.shellAction("comment-op", JSON.stringify({ ...payload, author: el.reviewAuthor }));
  } catch (e) {
    throw nitroError("edit_failed", e && e.message ? e.message : String(e), e);
  }
  el._dT && el._dT.touch && el._dT.touch();
  return out;
}

function findComment(list, id) {
  for (const c of list) {
    if (c.id === id) return c;
    for (const r of c.replies || []) if (r.id === id) return r;
  }
  return null;
}

function needText(text, who) {
  if (typeof text !== "string" || !text.trim()) throw nitroError("bad_argument", `${who}: text must be a non-empty string`);
}
function needId(id, who) {
  if (typeof id !== "string" || !id) throw nitroError("bad_argument", `${who}: id must be a non-empty string`);
}

/** Current editor selection (or caret word) as engine arguments; null when nothing is placed. */
function selectionArgs(el) {
  const f = el[SEL_ARG];
  return f ? f() : null;
}

async function addComment(el, opts) {
  if (el.localName !== "nitro-docx") throw nitroError("unsupported", "comments are only available on <nitro-docx>");
  const o = opts || {};
  needText(o.text, "addComment");
  if (el._readonly) throw nitroError("read_only", "comments cannot be changed in read-only mode");
  let where;
  if (o.range) where = { range: o.range };
  else if (o.selection) {
    where = selectionArgs(el);
    if (!where) throw nitroError("comment_bad_range", "addComment: there is no selection or caret to comment on");
  } else throw nitroError("bad_argument", "addComment: give a range or selection: true");
  const out = await runOp(el, { op: "add", text: o.text, ...where });
  const added = findComment((await readThreads(el)).comments, out.id);
  notify(el, "add", out.id);
  return added;
}

async function replyComment(el, id, text) {
  if (el.localName !== "nitro-docx") throw nitroError("unsupported", "comments are only available on <nitro-docx>");
  needId(id, "replyComment");
  needText(text, "replyComment");
  const out = await runOp(el, { op: "reply", id, text });
  const reply = findComment((await readThreads(el)).comments, out.id);
  notify(el, "reply", out.id, { parentId: id });
  return reply;
}

async function resolveComment(el, id, done = true) {
  if (el.localName !== "nitro-docx") throw nitroError("unsupported", "comments are only available on <nitro-docx>");
  needId(id, "resolveComment");
  if (typeof done !== "boolean") throw nitroError("bad_argument", "resolveComment: done must be a boolean");
  await runOp(el, { op: "resolve", id, done });
  notify(el, done ? "resolve" : "reopen", id);
  return findComment((await readThreads(el)).comments, id);
}

async function deleteComment(el, id) {
  if (el.localName !== "nitro-docx") throw nitroError("unsupported", "comments are only available on <nitro-docx>");
  needId(id, "deleteComment");
  await runOp(el, { op: "delete", id });
  notify(el, "delete", id);
}

async function editComment(el, id, text) {
  needId(id, "editComment");
  needText(text, "editComment");
  await runOp(el, { op: "edit", id, text });
  notify(el, "edit", id);
}

/** Install the host API on a `<nitro-docx>` after each document load. */
export function attach(el) {
  el.getComments = () => readThreads(el);
  el.addComment = (opts) => addComment(el, opts);
  el.replyComment = (id, text) => replyComment(el, id, text);
  el.resolveComment = (id, done) => resolveComment(el, id, done);
  el.deleteComment = (id) => deleteComment(el, id);
}

/** Highlights on or off (display only, never saved). */
export async function showHighlights(el, on) {
  const d = el._d;
  if (!d) return;
  await d.shellAction("cmd", on ? "review.comments-on" : "review.comments-off");
  el._tick();
}

const firstSpan = (el, id) => el.shadowRoot && el.shadowRoot.querySelector(`[data-cids~="${CSS.escape(id)}"]`);

function spansOf(el, id) {
  return el.shadowRoot ? Array.from(el.shadowRoot.querySelectorAll(`[data-cids~="${CSS.escape(id)}"]`)) : [];
}

/** Highlight the active comment's range with an outline (display only). */
function markActive(el, id, color) {
  const sr = el.shadowRoot;
  if (!sr) return;
  let st = sr.querySelector("style[data-cm]");
  if (!st) {
    st = document.createElement("style");
    st.dataset.cm = "";
    sr.appendChild(st);
  }
  st.textContent = id ? `[data-cids~="${CSS.escape(id)}"]{outline:2px solid ${color || "#1f6feb"};outline-offset:0;border-radius:2px}` : "";
}

/** Put the selection on a comment's range: the editor selection when editable, else the DOM's. */
async function selectRange(el, id) {
  const spans = spansOf(el, id);
  if (!spans.length) return;
  if (typeof el._nxSelectSpans === "function") {
    await el._nxSelectSpans(spans[0], spans[spans.length - 1]);
    return;
  }
  const a = spans[0].firstChild;
  const b = spans[spans.length - 1].firstChild;
  if (!a || !b) return;
  const range = document.createRange();
  range.setStart(a, 0);
  range.setEnd(b, b.data.length);
  const s = window.getSelection();
  s.removeAllRanges();
  s.addRange(range);
}

function scrollSpanIntoView(el, id) {
  const sp = firstSpan(el, id);
  const dom = el._r;
  if (!sp || !dom) return false;
  const r = sp.getBoundingClientRect();
  const d = dom.getBoundingClientRect();
  if (r.top < d.top + 40 || r.bottom > d.bottom - 40) dom.scrollTop += r.top - d.top - d.height / 3;
  return true;
}

const when = (iso) => (iso ? iso.replace("T", " ").replace(/:\d\dZ$/, "") : "");
const mk = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};
function btn(label, text, onClick, cls) {
  const b = mk("button", cls || "cm-b", text || label);
  b.type = "button";
  b.setAttribute("aria-label", label);
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    onClick(e);
  });
  return b;
}

/** Step to the previous (-1) / next (+1) comment, wrapping; scrolls and activates it. */
export async function stepComment(el, delta) {
  const list = (await readThreads(el)).comments;
  if (!list.length) return null;
  const ctl = el._cm;
  const cur = ctl && ctl.active ? list.findIndex((c) => c.id === ctl.active || (c.replies || []).some((r) => r.id === ctl.active)) : -1;
  const at = cur >= 0 ? cur : delta > 0 ? -1 : list.length;
  const next = (((at + delta) % list.length) + list.length) % list.length;
  const c = list[next];
  if (ctl) await ctl.activate(c.id, { select: true });
  else scrollSpanIntoView(el, c.id);
  return c;
}

/** Start a new comment on the current selection (or the word at the caret): opens the pane draft. */
export async function newComment(el) {
  if (!el._cm && el._cmMount) await el._cmMount();
  const ctl = el._cm;
  if (!ctl) throw nitroError("unsupported", "the comments pane is not available in this view");
  await ctl.draft();
}

/**
 * Mount the comments pane into an <aside>. `edit` shows the editing controls; `root` is the
 * frame whose width decides whether the pane overlays the page.
 */
export function mountCommentsPane({ pane, el, edit, root, signal }) {
  pane.innerHTML =
    '<div class="cm-head"><strong>Comments</strong><span class="cm-count"></span>' +
    '<button type="button" class="cm-x" aria-label="Close comments pane">×</button></div>' +
    '<div class="cm-lane"><div class="cm-inner" role="list" aria-label="Comment threads"></div></div>';
  const head = pane.querySelector(".cm-head");
  const lane = pane.querySelector(".cm-lane");
  const inner = pane.querySelector(".cm-inner");
  const count = pane.querySelector(".cm-count");
  const ctl = (el._cm = { active: null, activate, draft: openDraft, refresh, pane });
  let threads = [];
  let draftNode = null;
  let draftArgs = null;
  let seq = 0;
  const lastY = new Map();
  let queued = 0;
  let lastSig = "";

  const fail = (e) => el._emitError && el._emitError(e);

  pane.querySelector(".cm-x").addEventListener("click", () => {
    pane.hidden = true;
    root && root.dispatchEvent(new CustomEvent("nitro-comments-pane", { detail: { open: false } }));
    (el._v || el).focus({ preventScroll: true });
  });

  function editor(initial, label, onSubmit, onCancel) {
    const box = mk("div", "cm-ed");
    const ta = mk("textarea", "cm-ta");
    ta.value = initial || "";
    ta.rows = 3;
    ta.setAttribute("aria-label", label);
    const row = mk("div", "cm-act");
    const post = btn(`${label}: post`, "Post", async () => {
      if (!ta.value.trim()) return ta.focus();
      post.disabled = true;
      try {
        await onSubmit(ta.value.trim());
      } catch (e) {
        post.disabled = false;
        fail(e);
      }
    });
    post.classList.add("cm-primary");
    const cancel = btn(`${label}: cancel`, "Cancel", onCancel);
    row.append(post, cancel);
    ta.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") {
        e.preventDefault();
        onCancel();
      } else if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        post.click();
      }
    });
    // Keep keystrokes in the textarea out of the document's key handling.
    for (const t of ["keyup", "keypress", "beforeinput", "input"]) ta.addEventListener(t, (e) => e.stopPropagation());
    box.append(ta, row);
    return { box, ta };
  }

  function bubble(c, isReply, root) {
    const w = mk("div", isReply ? "cm-reply" : "cm-main");
    const who = mk("div", "cm-who");
    who.append(mk("strong", null, c.author || "Unknown"), mk("span", "cm-when", when(c.date)));
    w.append(who);
    const body = mk("div", "cm-text", c.text);
    w.append(body);
    if (edit) {
      const bar = mk("div", "cm-act");
      if (!isReply) {
        bar.append(
          btn(`Reply to comment by ${c.author}`, "Reply", () => openReply(c, root)),
          btn(c.resolved ? `Reopen comment by ${c.author}` : `Resolve comment by ${c.author}`, c.resolved ? "Reopen" : "Resolve", () =>
            act(() => resolveComment(el, c.id, !c.resolved)),
          ),
        );
      }
      if (c.author === el.reviewAuthor) {
        bar.append(btn(`Edit comment by ${c.author}`, "Edit", () => openEdit(c, w, body, bar)));
      }
      bar.append(btn(`Delete comment by ${c.author}`, "Delete", () => act(() => deleteComment(el, c.id))));
      w.append(bar);
    }
    return w;
  }

  async function act(fn) {
    try {
      await fn();
      await refresh();
    } catch (e) {
      fail(e);
    }
  }

  function openReply(c, card) {
    const old = card.querySelector(".cm-ed");
    if (old) return old.querySelector("textarea").focus();
    const { box, ta } = editor("", `Reply to ${c.author}`, (t) => act(() => replyComment(el, c.id, t)), () => {
      box.remove();
      card.focus();
    });
    card.append(box);
    ta.focus();
  }

  function openEdit(c, w, body, bar) {
    const { box, ta } = editor(c.text, `Edit comment by ${c.author}`, (t) => act(async () => (await runOp(el, { op: "edit", id: c.id, text: t }), notify(el, "edit", c.id))), () => {
      box.remove();
      body.hidden = false;
      bar.hidden = false;
    });
    body.hidden = true;
    bar.hidden = true;
    w.append(box);
    ta.focus();
  }

  async function openDraft() {
    if (!edit) throw nitroError("read_only", "comments cannot be changed in read-only mode");
    const where = selectionArgs(el);
    if (el.shadowRoot.querySelector(".dom[data-story]")) throw nitroError("comment_bad_range", "A header or footer takes no comments, as in Word.");
    if (!where) throw nitroError("comment_bad_range", "place the cursor or select text to comment on");
    pane.hidden = false;
    root && root.dispatchEvent(new CustomEvent("nitro-comments-pane", { detail: { open: true } }));
    draftArgs = where;
    if (draftNode) draftNode.remove();
    const card = mk("div", "cm-card cm-draft");
    card.setAttribute("role", "listitem");
    card.setAttribute("aria-label", "New comment");
    card.tabIndex = 0;
    const { box, ta } = editor("", "New comment", async (text) => {
      const out = await runOp(el, { op: "add", text, ...draftArgs });
      notify(el, "add", out.id);
      closeDraft();
      await refresh();
      await activate(out.id, { select: false });
    }, closeDraft);
    card.append(box);
    draftNode = card;
    inner.prepend(card);
    layout();
    ta.focus();
  }

  function closeDraft() {
    if (draftNode) draftNode.remove();
    draftNode = null;
    draftArgs = null;
    layout();
  }

  function render() {
    inner.replaceChildren();
    count.textContent = threads.length ? `${threads.length} comment${threads.length === 1 ? "" : "s"}` : "";
    if (!threads.length && !draftNode) {
      const none = mk("p", "cm-empty", "No comments");
      inner.append(none);
    }
    if (draftNode) inner.append(draftNode);
    for (const c of threads) {
      const card = mk("div", "cm-card" + (c.resolved ? " cm-done" : ""));
      card.dataset.id = c.id;
      card.setAttribute("role", "listitem");
      card.tabIndex = 0;
      card.style.setProperty("--cm", c.color || "#999");
      card.setAttribute(
        "aria-label",
        `${c.resolved ? "Resolved comment" : "Comment"} by ${c.author || "Unknown"}${c.excerpt ? ` on "${c.excerpt.slice(0, 60)}"` : ""}${c.replies.length ? `, ${c.replies.length} repl${c.replies.length === 1 ? "y" : "ies"}` : ""}`,
      );
      if (c.excerpt) card.append(mk("div", "cm-quote", c.excerpt.length > 80 ? c.excerpt.slice(0, 80) + "…" : c.excerpt));
      card.append(bubble(c, false, card));
      for (const r of c.replies) card.append(bubble(r, true, card));
      if (c.resolved) card.append(mk("div", "cm-flag", "Resolved"));
      card.addEventListener("click", (e) => {
        // Typing or pressing a button inside the card is not a request to jump to the text.
        if (e.target.closest && e.target.closest(".cm-ed, button")) return;
        void activate(c.id, { select: true });
      });
      card.addEventListener("keydown", (e) => {
        if (e.target === card && (e.key === "Enter" || e.key === " ")) {
          e.preventDefault();
          void activate(c.id, { select: true });
        }
      });
      inner.append(card);
    }
    layout();
  }

  /** Place cards beside their anchors in document coordinates; push down on overlap. */
  function layout() {
    queued = 0;
    const dom = el._r;
    const cards = Array.from(inner.children).filter((n) => n.classList.contains("cm-card"));
    if (!dom || !cards.length || pane.hidden) return;
    const dr = dom.getBoundingClientRect();
    let bottom = 0;
    const gap = 8;
    // Not enough room beside the page (narrow frame): stack in order instead of aligning.
    const aligned = lane.clientHeight > 0 && !(root && root.clientWidth < 560);
    for (const card of cards) {
      card.style.position = "absolute";
      const id = card.dataset.id;
      let want = bottom;
      if (aligned && id) {
        const sp = firstSpan(el, id);
        if (sp) {
          want = sp.getBoundingClientRect().top - dr.top + dom.scrollTop;
          lastY.set(id, want);
        } else if (lastY.has(id)) want = lastY.get(id);
      }
      const top = Math.max(want, bottom);
      card.style.top = top + "px";
      bottom = top + card.offsetHeight + gap;
    }
    inner.style.height = bottom + "px";
    lane.scrollTop = aligned ? dom.scrollTop : lane.scrollTop;
  }
  const schedule = () => {
    if (!queued) queued = requestAnimationFrame(layout);
  };

  async function refresh() {
    const mine = ++seq;
    let data;
    try {
      data = await readThreads(el);
    } catch (e) {
      return fail(e), 0;
    }
    if (mine !== seq) return threads.length;
    const sig = JSON.stringify(data.comments);
    // Unchanged: keep the DOM (a half-typed reply must survive a repaint), only re-align.
    if (sig === lastSig && inner.childElementCount) return layout(), threads.length;
    lastSig = sig;
    threads = data.comments;
    render();
    if (ctl.active) mark(ctl.active);
    return threads.length;
  }

  function mark(id) {
    const c = threads.find((t) => t.id === id || t.replies.some((r) => r.id === id));
    markActive(el, c ? c.id : null, c && c.color);
    for (const n of inner.children) {
      if (n.dataset && n.dataset.id) n.toggleAttribute("aria-current", !!c && n.dataset.id === c.id);
      if (n.dataset && n.dataset.id) n.classList.toggle("cm-active", !!c && n.dataset.id === c.id);
    }
  }

  /** Make a comment current: its card is marked and shown, its range outlined and (on request) selected. */
  async function activate(id, { select = false, focusCard = false } = {}) {
    const c = threads.find((t) => t.id === id || t.replies.some((r) => r.id === id));
    ctl.active = c ? c.id : id;
    if (pane.hidden) {
      pane.hidden = false;
      root && root.dispatchEvent(new CustomEvent("nitro-comments-pane", { detail: { open: true } }));
      layout();
    }
    mark(ctl.active);
    const card = inner.querySelector(`.cm-card[data-id="${CSS.escape(ctl.active)}"]`);
    if (select) {
      scrollSpanIntoView(el, ctl.active);
      layout();
      try {
        await selectRange(el, ctl.active);
      } catch (e) {
        fail(e);
      }
    }
    if (card) {
      if (focusCard) card.focus({ preventScroll: true });
      const lr = lane.getBoundingClientRect();
      const cr = card.getBoundingClientRect();
      if (cr.top < lr.top || cr.bottom > lr.bottom) lane.scrollTop += cr.top - lr.top - 20;
    }
  }

  // A click on commented text makes its comment current (`mousedown`: the editor repaints
  // on press, so by `mouseup` and `click` the target is no longer the commented text); read-only also moves focus to its card
  // (an editable document keeps the caret so typing is not interrupted).
  const sr = el.shadowRoot;
  sr &&
    sr.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      const hit = e.target && e.target.closest && e.target.closest("[data-cids]");
      if (!hit || !threads.length) return;
      const ids = hit.dataset.cids.split(" ").filter(Boolean);
      const root1 = threads.find((t) => ids.includes(t.id) || t.replies.some((r) => ids.includes(r.id)));
      if (root1) void activate(root1.id, { select: false, focusCard: !edit });
    });

  // Keep cards beside their text through scrolling, zoom, edits and repaints.
  el._r && el._r.addEventListener("scroll", schedule, { passive: true, signal });
  new MutationObserver(schedule).observe(el._r || sr, { childList: true, subtree: true });
  new ResizeObserver(schedule).observe(pane);
  for (const t of ["nitro-edit", "nitro-change", "nitro-parse-complete", "nitro-first-paint"]) el.addEventListener(t, () => void refresh(), { signal });
  void refresh();
  return ctl;
}
