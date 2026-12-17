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

const when = (iso) => (iso ? iso.replace("T", " ").replace(/(:\d\d)?(\.\d+)?Z$/, "") : "");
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
const initials = (c) => c.initials || (c.author || "?").split(/\s+/).map((w) => w[0] || "").join("").slice(0, 2).toUpperCase();

/**
 * Mount the comments pane into an <aside>, and the markers onto `marks` (a layer over the stage).
 * `send(op, arg)` is the ribbon's action path (so the rail and the chrome stay in step); `slide()` is the current slide.
 */
export function mountPane({ pane, marks, el, edit, root, send, slide }) {
  pane.classList.add("cm-flow");
  pane.innerHTML =
    '<div class="cm-head"><strong>Comments</strong><span class="cm-count"></span>' +
    '<button type="button" class="cm-x" aria-label="Close comments pane">×</button></div>' +
    '<div class="cm-lane"><div class="cm-inner" role="list" aria-label="Comment threads"></div></div>';
  const lane = pane.querySelector(".cm-lane");
  const inner = pane.querySelector(".cm-inner");
  const count = pane.querySelector(".cm-count");
  const fail = (e) => el._emitError && el._emitError(e);
  const ctl = { active: null, refresh, step, draft, activate, sync, pane };
  let all = [];
  let draftCard = null;
  let lastSig = "";
  let seq = 0;
  const show = (open) => {
    if (pane.hidden === !open) return;
    pane.hidden = !open;
    root && root.dispatchEvent(new CustomEvent("nitro-comments-pane", { detail: { open } }));
  };
  pane.querySelector(".cm-x").addEventListener("click", () => show(false));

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
    row.append(post, btn(`${label}: cancel`, "Cancel", onCancel));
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
    // Keystrokes in the box are not slide shortcuts (Delete would remove the selected shape).
    for (const t of ["keyup", "keypress", "beforeinput", "input", "paste", "copy", "cut"]) ta.addEventListener(t, (e) => e.stopPropagation());
    box.append(ta, row);
    return { box, ta };
  }

  async function act(fn) {
    try {
      await fn();
      await refresh(true);
    } catch (e) {
      fail(e);
    }
  }
  const cmd = (id, args) => run(el, id, args, send);

  function bubble(c, thread, card) {
    const w = mk("div", thread ? "cm-reply" : "cm-main");
    const who = mk("div", "cm-who");
    who.append(mk("span", "cm-av", initials(c)), mk("strong", null, c.author || "Unknown"), mk("span", "cm-when", when(c.created)));
    const body = mk("div", "cm-text", c.text);
    w.append(who, body);
    if (!edit) return w;
    const bar = mk("div", "cm-act");
    if (!thread)
      bar.append(
        btn(`Reply to comment by ${c.author}`, "Reply", () => openReply(c, card)),
        btn(c.resolved ? `Reopen comment by ${c.author}` : `Resolve comment by ${c.author}`, c.resolved ? "Reopen" : "Resolve", () =>
          act(() => cmd("review.comment-resolve", { id: c.id, done: !c.resolved })),
        ),
      );
    if (c.author === author(el))
      bar.append(
        btn(`Edit comment by ${c.author}`, "Edit", () => {
          const { box, ta } = editor(c.text, `Edit comment by ${c.author}`, (t) => act(() => cmd("review.comment-edit", { id: c.id, text: t })), () => {
            box.remove();
            body.hidden = bar.hidden = false;
          });
          body.hidden = bar.hidden = true;
          w.append(box);
          ta.focus();
        }),
      );
    // Deleting a reply removes the reply; deleting the first comment removes the thread (as PowerPoint does).
    bar.append(btn(thread ? `Delete reply by ${c.author}` : `Delete thread by ${c.author}`, "Delete", () => act(() => cmd("review.comment-delete", { id: c.id }))));
    w.append(bar);
    return w;
  }

  function openReply(c, card) {
    const old = card.querySelector(".cm-ed");
    if (old) return old.querySelector("textarea").focus();
    const { box, ta } = editor("", `Reply to ${c.author}`, (t) => act(() => cmd("review.comment-reply", { id: c.id, text: t })), () => {
      box.remove();
      card.focus();
    });
    card.append(box);
    ta.focus();
  }

  /** New Comment: a draft card at the top of the pane; Post sends one `review.comment-new` on this slide. */
  async function draft() {
    if (!edit) throw nitroError("read_only", "comments cannot be changed in read-only mode");
    show(true);
    if (draftCard) return draftCard.querySelector("textarea").focus();
    const card = mk("div", "cm-card cm-draft");
    card.setAttribute("role", "listitem");
    card.setAttribute("aria-label", "New comment");
    const close = () => {
      card.remove();
      draftCard = null;
      render();
    };
    const { box, ta } = editor("", "New comment", async (text) => {
      const before = new Set(all.map((c) => c.id));
      await cmd("review.comment-new", { text });
      close();
      await refresh(true);
      const added = all.find((c) => !before.has(c.id));
      if (added) activate(added.id);
    }, close);
    card.append(box);
    draftCard = card;
    render();
    ta.focus();
  }

  function render() {
    const at = slide();
    const here = all.filter((c) => c.slide === at);
    inner.replaceChildren();
    count.textContent = here.length ? `Slide ${at + 1}: ${here.length} comment${here.length === 1 ? "" : "s"}` : "";
    if (draftCard) inner.append(draftCard);
    if (!here.length && !draftCard) {
      inner.append(mk("p", "cm-empty", all.length ? "No comments on this slide" : "No comments"));
      if (edit) inner.append(btn("New comment", "New comment", () => void draft().catch(fail), "cm-b cm-primary"));
    }
    for (const c of here) {
      const card = mk("div", "cm-card" + (c.resolved ? " cm-done" : "") + (c.id === ctl.active ? " cm-active" : ""));
      card.dataset.id = c.id;
      card.setAttribute("role", "listitem");
      card.tabIndex = 0;
      if (c.id === ctl.active) card.setAttribute("aria-current", "true");
      card.setAttribute("aria-label", `${c.resolved ? "Resolved comment" : "Comment"} by ${c.author || "Unknown"}${c.replies.length ? `, ${c.replies.length} repl${c.replies.length === 1 ? "y" : "ies"}` : ""}`);
      card.append(bubble(c, false, card));
      for (const r of c.replies) card.append(bubble(r, true, card));
      if (c.resolved) card.append(mk("div", "cm-flag", "Resolved"));
      card.addEventListener("click", (e) => {
        if (!(e.target.closest && e.target.closest(".cm-ed, button"))) activate(c.id);
      });
      inner.append(card);
    }
    paintMarks();
  }

  /** The speech-bubble markers on the slide, at each comment's position (PowerPoint's comment icons). */
  function paintMarks() {
    if (!marks) return;
    const ssw = Number(el._ch && el._ch.querySelector("[data-pssw]")?.dataset.pssw) * 914400;
    const ssh = Number(el._ch && el._ch.querySelector("[data-pssh]")?.dataset.pssh) * 914400;
    const s = el._pr && el._pr();
    const at = slide();
    const here = all.filter((c) => c.slide === at && c.pos);
    marks.replaceChildren();
    if (!here.length || !s || !s.width || !(ssw > 0) || !(ssh > 0)) return;
    const box = marks.getBoundingClientRect();
    for (const c of here) {
      const b = btn(`Comment by ${c.author || "Unknown"}${c.resolved ? " (resolved)" : ""}: open`, initials(c), () => activate(c.id, true), "cm-mark");
      b.classList.toggle("cm-done", !!c.resolved);
      b.classList.toggle("cm-active", c.id === ctl.active);
      b.style.left = `${s.left - box.left + (c.pos[0] / ssw) * s.width}px`;
      b.style.top = `${s.top - box.top + (c.pos[1] / ssh) * s.height}px`;
      marks.append(b);
    }
  }

  /** Make a thread current: its card is marked and scrolled to; `open` shows the pane too. */
  function activate(id, open) {
    const c = find(all, id);
    ctl.active = c ? c.parentId || c.id : null;
    if (open) show(true);
    render();
    const card = ctl.active && inner.querySelector(`.cm-card[data-id="${CSS.escape(ctl.active)}"]`);
    if (card) {
      const lr = lane.getBoundingClientRect();
      const cr = card.getBoundingClientRect();
      if (cr.top < lr.top || cr.bottom > lr.bottom) lane.scrollTop += cr.top - lr.top - 20;
      if (open) card.focus({ preventScroll: true });
    }
  }

  /** Previous (-1) / Next (+1) comment across the deck, wrapping; moves to its slide. */
  async function step(delta) {
    await refresh();
    if (!all.length) return null;
    const cur = ctl.active ? all.findIndex((c) => c.id === ctl.active) : -1;
    const at = slide();
    let next;
    if (cur >= 0) next = (((cur + delta) % all.length) + all.length) % all.length;
    // With no current comment, start from the current slide: Next is the first on it or after it, Previous the
    // last on it or before it (wrapping round the deck when there is none).
    else if (delta > 0) next = Math.max(0, all.findIndex((c) => c.slide >= at));
    else next = all.findLastIndex((c) => c.slide <= at) >= 0 ? all.findLastIndex((c) => c.slide <= at) : all.length - 1;
    const c = all[next];
    if (c.slide !== at) await send("sheet", String(c.slide));
    activate(c.id, true);
    return c;
  }

  async function refresh(force) {
    const mine = ++seq;
    let data;
    try {
      data = await readThreads(el);
    } catch (e) {
      return fail(e), all.length;
    }
    if (mine !== seq) return all.length;
    const sig = JSON.stringify(data.comments) + "|" + slide();
    // Unchanged: keep the DOM, so a half-typed reply survives a repaint of the slide.
    if (!force && sig === lastSig && inner.childElementCount) return paintMarks(), all.length;
    lastSig = sig;
    all = data.comments;
    if (ctl.active && !find(all, ctl.active)) ctl.active = null;
    render();
    return all.length;
  }

  /** The ribbon's sync: the slide or the comments changed (`key` is the chrome's comment data), or the slide moved. */
  let lastKey = null;
  function sync(key) {
    if (key !== lastKey) {
      lastKey = key;
      void refresh();
    } else paintMarks();
  }

  el.addEventListener("nitro-load", () => void refresh());
  el._r && el._r.addEventListener("scroll", () => paintMarks(), { passive: true });
  new ResizeObserver(() => paintMarks()).observe(marks || pane);
  void refresh();
  return ctl;
}
