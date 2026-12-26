// SPDX-License-Identifier: MIT
// The comments pane of PowerPoint and Excel: the threads of the current slide or sheet, with Reply, Edit, Resolve and
// Delete, the New Comment draft and Previous / Next. What a comment is and how it changes comes from `src`
// (`paneSource` in pptx-comments.js and xlsx-comments.js). Lazy: loaded when the pane is first needed.
import { undoKey } from "./undo-key.js";

const nitroError = (code, message) => Object.assign(new Error(message), { name: "NitroError", code });
/** The comment or reply `id`, a reply with its thread's `slide` and `parentId`. */
const find = (list, id) => {
  for (const c of list) {
    if (c.id === id) return c;
    for (const r of c.replies || []) if (r.id === id) return { ...r, slide: c.slide, parentId: c.id };
  }
  return null;
};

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
 * Mount the comments pane into an <aside>, and the markers onto `marks` (a layer over the stage). `slide()` is the
 * current slide or sheet, and `src` is where the comments live: `read()` (threads with their `slide`), `add`, `reply`,
 * `edit`, `resolve`, `remove`, `author()`, `go(slide)`, the words of the pane, and optionally `target()` (what New Comment
 * is about, asked when the draft opens), `label(c)` (a line above the comment), `open(c)` (go to what it is about) and
 * `here(data)` (the thread of the current selection). `signal` ends the listeners on the element.
 */
export function mountPane({ pane, marks, el, edit, root, slide, src, signal }) {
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
  pane.querySelector(".cm-x").addEventListener("click", () => {
    show(false);
    // The pressed button is gone with the pane: the keyboard goes back to the document.
    (el._v || el).focus({ preventScroll: true });
  });
  pane.addEventListener("keydown", (e) => void undoKey(el, e));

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
          act(() => src.resolve(c.id, !c.resolved)),
        ),
      );
    if (c.author === src.author())
      bar.append(
        btn(`Edit comment by ${c.author}`, "Edit", () => {
          const { box, ta } = editor(c.text, `Edit comment by ${c.author}`, (t) => act(() => src.edit(c.id, t)), () => {
            box.remove();
            body.hidden = bar.hidden = false;
          });
          body.hidden = bar.hidden = true;
          w.append(box);
          ta.focus();
        }),
      );
    // Deleting a reply removes the reply; deleting the first comment removes the thread (as PowerPoint does).
    bar.append(btn(thread ? `Delete reply by ${c.author}` : `Delete thread by ${c.author}`, "Delete", () => act(() => src.remove(c.id))));
    w.append(bar);
    return w;
  }

  function openReply(c, card) {
    const old = card.querySelector(".cm-ed");
    if (old) return old.querySelector("textarea").focus();
    const { box, ta } = editor("", `Reply to ${c.author}`, (t) => act(() => src.reply(c.id, t)), () => {
      box.remove();
      card.focus();
    });
    card.append(box);
    ta.focus();
  }

  /** New Comment: a draft card at the top of the pane; Post sends one `src.add`. */
  async function draft() {
    if (!edit) throw nitroError("read_only", "comments cannot be changed in read-only mode");
    show(true);
    if (draftCard) return draftCard.querySelector("textarea").focus();
    const target = src.target ? await src.target() : null;
    if (target && target.id) {
      // The place has a comment already: New Comment answers it.
      await refresh(true);
      activate(target.id);
      const c = find(all, target.id);
      const at = c && inner.querySelector(`.cm-card[data-id="${CSS.escape(c.id)}"]`);
      return at && openReply(c, at);
    }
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
      await src.add(text, target);
      close();
      await refresh(true);
      const added = all.find((c) => !before.has(c.id));
      if (added) activate(added.id);
    }, close);
    if (target) card.append(mk("div", "cm-quote", target.label));
    card.append(box);
    draftCard = card;
    render();
    ta.focus();
  }

  function render() {
    const at = slide();
    const here = all.filter((c) => c.slide === at);
    inner.replaceChildren();
    count.textContent = here.length ? src.words.count(at, `${here.length} comment${here.length === 1 ? "" : "s"}`) : "";
    if (draftCard) inner.append(draftCard);
    if (!here.length && !draftCard) {
      inner.append(mk("p", "cm-empty", all.length ? src.words.none : "No comments"));
      if (edit) inner.append(btn("New comment", "New comment", () => void draft().catch(fail), "cm-b cm-primary"));
    }
    for (const c of here) {
      const card = mk("div", "cm-card" + (c.resolved ? " cm-done" : "") + (c.id === ctl.active ? " cm-active" : ""));
      card.dataset.id = c.id;
      card.setAttribute("role", "listitem");
      card.tabIndex = 0;
      if (c.id === ctl.active) card.setAttribute("aria-current", "true");
      card.setAttribute("aria-label", `${c.resolved ? "Resolved comment" : "Comment"} by ${c.author || "Unknown"}${c.replies.length ? `, ${c.replies.length} repl${c.replies.length === 1 ? "y" : "ies"}` : ""}`);
      if (src.label) card.append(mk("div", "cm-quote", src.label(c)));
      card.append(bubble(c, false, card));
      for (const r of c.replies) card.append(bubble(r, true, card));
      if (c.resolved) card.append(mk("div", "cm-flag", "Resolved"));
      card.addEventListener("click", (e) => {
        if (!(e.target.closest && e.target.closest(".cm-ed, button"))) {
          activate(c.id);
          if (src.open) void src.open(c).catch(fail);
        }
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

  /** The current thread's card is outlined and in view; nothing half-typed is touched. */
  function markActive() {
    for (const card of inner.querySelectorAll(".cm-card[data-id]")) {
      const on = card.dataset.id === ctl.active;
      card.classList.toggle("cm-active", on);
      if (on) card.setAttribute("aria-current", "true");
      else card.removeAttribute("aria-current");
      if (on) card.scrollIntoView({ block: "nearest" });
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
    if (src.open) await src.open(c);
    else if (c.slide !== at) await src.go(c.slide);
    activate(c.id, true);
    return c;
  }

  async function refresh(force) {
    const mine = ++seq;
    let data;
    try {
      data = await src.read();
    } catch (e) {
      return fail(e), all.length;
    }
    if (mine !== seq) return all.length;
    // The thread of the selected cell is the current one; elsewhere the last one opened stays current.
    const own = src.here ? src.here(data) : null;
    const moved = own && own !== ctl.active;
    if (moved) ctl.active = own;
    const sig = JSON.stringify(data.comments) + "|" + slide();
    // Unchanged: keep the DOM, so a half-typed reply survives a repaint of the slide.
    if (!force && sig === lastSig && inner.childElementCount) {
      if (moved) markActive();
      return paintMarks(), all.length;
    }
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

  el.addEventListener("nitro-load", () => void refresh(), { signal });
  el._r && el._r.addEventListener("scroll", () => paintMarks(), { passive: true, signal });
  new ResizeObserver(() => paintMarks()).observe(marks || pane);
  void refresh();
  return ctl;
}
