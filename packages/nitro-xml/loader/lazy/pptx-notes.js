// SPDX-License-Identifier: MIT
// Speaker-notes pane for pptx (#541): a resizable pane under the slide, toggled from the status bar.
// Lazy chunk: the ribbon frame imports it on the first Notes click, so it never counts toward the
// first-load budget. The engine owns the notes text and the undo history (`host-notes` read,
// `setNotesText` edit); this file only moves text between a <textarea> and those two calls.
const CSS = `
.ox[data-notes] .stage{flex-direction:column}
.ox[data-notes] .stage>*:not(.over){min-height:0}
.ox .stage>.nts{flex:none;min-width:0;display:flex;flex-direction:column;border-top:1px solid var(--bd);background:var(--bg)}
.ox .stage>.nts[hidden]{display:none}
.nts .ntr{flex:none;display:flex;align-items:center;justify-content:center;height:9px;margin-top:-5px;z-index:2;cursor:row-resize;touch-action:none;outline:0}
.nts .ntr::before{content:"";width:40px;height:3px;border-radius:var(--rs,var(--nx-radius-sm,2px));background:color-mix(in srgb,var(--fg) 32%,transparent);transition:background var(--nx-dur-1,80ms) linear}
.nts .ntr:hover::before,.nts .ntr:active::before,.nts .ntr:focus-visible::before{background:var(--acc)}
.nts .ntr:focus-visible{box-shadow:0 0 0 2px var(--acc)}
.nts[data-anim=in]{animation:nts-in var(--nx-dur-3,200ms) var(--nx-ease-out,cubic-bezier(.1,.9,.2,1))}
.nts[data-anim=out]{animation:nts-out var(--nx-dur-3,200ms) var(--nx-ease-out,cubic-bezier(.1,.9,.2,1)) forwards}
@keyframes nts-in{from{transform:translateY(100%)}}
@keyframes nts-out{to{transform:translateY(100%)}}
@media(prefers-reduced-motion:reduce){.nts[data-anim]{animation:none}.nts .ntr::before{transition:none}}
.nts textarea{flex:1;min-height:0;box-sizing:border-box;width:100%;resize:none;border:0;outline:0;padding:8px 12px;background:var(--bg);color:var(--fg);font:var(--t-md,var(--nx-text-md,13px))/1.45 var(--fnt,var(--nx-font-sans,system-ui,sans-serif))}
.nts textarea:focus-visible{box-shadow:inset 0 0 0 2px var(--acc)}
`;
const MIN = 60;
const IDLE_MS = 1000; // a pause longer than this starts a new undo step
const SEND_MS = 120;

const fail = (code, message) => Object.assign(new Error(message), { code });

/**
 * @param {{ root: HTMLElement, el: HTMLElement, stage: HTMLElement, button: HTMLButtonElement,
 *   edit: boolean, onEdit: () => void }} o
 */
export function attachNotes(o) {
  const { root, el, stage, button, edit } = o;
  const style = document.createElement("style");
  style.textContent = CSS;
  root.append(style);
  const pane = document.createElement("div");
  pane.className = "nts";
  pane.hidden = true;
  pane.setAttribute("role", "region");
  pane.setAttribute("aria-label", "Speaker notes");
  pane.innerHTML =
    '<div class="ntr" role="separator" aria-orientation="horizontal" aria-label="Resize notes" aria-valuemin="60" aria-valuenow="130" tabindex="0"></div><textarea data-testid="notes-text" aria-label="Notes" placeholder="Click to add notes" spellcheck="true"></textarea>';
  pane.style.height = "130px";
  stage.append(pane);
  const grip = pane.querySelector(".ntr");
  const box = pane.querySelector("textarea");
  box.readOnly = !edit;
  pane.dataset.testid = "notes-pane";

  let open = false;
  let slide = -1; // engine slide index the box is showing
  let at = null; // ribbon's current slide position, to notice slide changes
  let pending = null; // text typed but not yet sent: { slide, text }
  let sending = Promise.resolve();
  let timer = 0;
  let lastType = 0;
  let lastSlide = -1;
  let gen = 0;

  const report = (e) => (el._emitError ? el._emitError(e) : console.error("nitro-xml: notes", e));
  const guard = (p) => p.catch(report);

  async function read() {
    const d = el._d;
    if (!d) throw fail("NITRO_NOTES_NO_DOCUMENT", "nitro-xml: open a presentation before using notes");
    if (d._worker && d._request && d._events) {
      d._events.flushNow();
      const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "host-notes", arg: "" }));
      return JSON.parse(msg.result);
    }
    return d.shellAction("host-notes", "");
  }

  async function refresh() {
    if (!open) return;
    const mine = ++gen;
    await flush();
    const r = await read();
    if (mine !== gen || pending) return;
    slide = r.slide;
    if (box.value !== r.notes) box.value = r.notes;
  }

  function send() {
    clearTimeout(timer);
    timer = 0;
    const job = pending;
    if (!job) return sending;
    pending = null;
    const now = Date.now();
    const merge = job.slide === lastSlide && now - lastType < IDLE_MS;
    lastType = now;
    lastSlide = job.slide;
    sending = sending.then(async () => {
      await el._d.applyEdit(JSON.stringify({ command: "setNotesText", slideIndex: job.slide, text: job.text, merge }));
      o.onEdit();
    });
    return sending;
  }

  /** Send any typed text now; resolves once the engine has it. */
  async function flush() {
    if (pending) await send();
    await sending;
  }

  box.addEventListener("input", () => {
    if (!edit || slide < 0) return;
    pending = { slide, text: box.value };
    if (!timer) timer = setTimeout(() => guard(send()), SEND_MS);
  });
  box.addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    const k = (e.key || "").toLowerCase();
    if (!edit || !mod || e.altKey || (k !== "z" && k !== "y")) return;
    // The browser's own textarea history would fight the engine's: route undo/redo to the engine.
    e.preventDefault();
    e.stopPropagation();
    const op = k === "y" || e.shiftKey ? "edit.redo" : "edit.undo";
    guard(flush().then(() => el.shellAction("cmd", op)).then(() => { lastSlide = -1; return refresh(); }));
  });
  // A new burst starts when the box is left, so typing elsewhere and returning is a separate undo step.
  box.addEventListener("blur", () => {
    guard(flush().then(() => (lastSlide = -1)));
  });

  // Pane height: drag the separator, or focus it and use Up/Down (Home/End for the limits).
  const setHeight = (h) => {
    const max = Math.max(MIN, stage.getBoundingClientRect().height - 120);
    const v = Math.round(Math.max(MIN, Math.min(max, h)));
    pane.style.height = v + "px";
    grip.setAttribute("aria-valuenow", String(v));
    grip.setAttribute("aria-valuemax", String(Math.round(max)));
  };
  grip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    grip.setPointerCapture(e.pointerId);
    const y0 = e.clientY;
    const h0 = pane.getBoundingClientRect().height;
    const mv = (m) => setHeight(h0 - (m.clientY - y0));
    const up = () => {
      grip.removeEventListener("pointermove", mv);
      grip.removeEventListener("pointerup", up);
      grip.removeEventListener("pointercancel", up);
    };
    grip.addEventListener("pointermove", mv);
    grip.addEventListener("pointerup", up);
    grip.addEventListener("pointercancel", up);
  });
  grip.addEventListener("keydown", (e) => {
    const h = pane.getBoundingClientRect().height;
    const to = e.key === "ArrowUp" ? h + 16 : e.key === "ArrowDown" ? h - 16 : e.key === "Home" ? 1e6 : e.key === "End" ? MIN : null;
    if (to === null) return;
    e.preventDefault();
    e.stopPropagation();
    setHeight(to);
  });

  // The layout changes at once (so the slide refits once, not on every frame); the pane slides over it with a
  // compositor-only transform. Closing keeps the room until the pane has slid out.
  const slid = () => parseFloat(getComputedStyle(pane).animationDuration) > 0 && getComputedStyle(pane).animationName !== "none";
  function park() {
    pane.removeAttribute("data-anim");
    if (open) return;
    pane.hidden = true;
    root.removeAttribute("data-notes");
  }
  pane.addEventListener("animationend", (e) => e.target === pane && park());
  function toggle(next = !open) {
    open = next;
    button.setAttribute("aria-pressed", String(open));
    if (open) {
      pane.hidden = false;
      root.setAttribute("data-notes", "");
      setHeight(pane.getBoundingClientRect().height || 130);
      pane.dataset.anim = "in";
      if (!slid()) pane.removeAttribute("data-anim");
      guard(refresh());
    } else {
      pane.dataset.anim = "out";
      if (!slid()) park();
      guard(flush());
    }
  }

  // Save through the element must include notes still in the debounce window.
  const save = el.save && el.save.bind(el);
  if (save) el.save = async (...a) => (await flush(), save(...a));

  return {
    /** The ribbon's current slide position changed (or the first sync). */
    sync(pos) {
      if (pos === at) return;
      at = pos;
      if (open) guard(refresh());
    },
    toggle,
    /** Find: show this slide's notes with the code points `[start, end)` selected (the keyboard stays where it was). */
    async reveal(start, end) {
      if (!open) toggle(true);
      await refresh();
      const points = [...box.value];
      if (end > points.length || start > end) throw fail("NITRO_NOTES_RANGE", `nitro-xml: the notes hold ${points.length} characters, not ${end}`);
      box.setSelectionRange(points.slice(0, start).join("").length, points.slice(0, end).join("").length);
    },
    /** Like `refresh`, but a failure rejects (Replace reports it in the dialog). */
    refreshNow: () => refresh(),
    /** Send any typed notes now, so a search sees them. */
    flush,
    /** Something other than the pane changed the deck (undo from the ribbon, a new file). */
    refresh: () => guard(refresh()),
    get open() {
      return open;
    },
    destroy() {
      clearTimeout(timer);
      if (save) el.save = save;
      pane.remove();
      style.remove();
    },
  };
}
