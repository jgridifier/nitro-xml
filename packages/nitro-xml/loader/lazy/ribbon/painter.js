// SPDX-License-Identifier: MIT
// Format Painter brush for Home > Clipboard (#589). The engine holds the copied formatting; this keeps only the
// brush mode: armed once, or sticky after a double-click, until the paint lands (once), Esc, or the button is pressed
// again. A paint runs on the pointer-up that finishes picking the target (a click or a drag). The brush cursor is the
// `data-painter` attribute on the viewer, styled in style.js (SHADOW_CSS). A refusal from the engine
// (`painter_*` code: merge overlap, nothing copied, ...) is shown in a message and also reaches the host as an
// `error` event.
import { fromFrame, offFrame } from "../frame-scope.js";
const COPY = "home.format-painter";
const PASTE = "home.format-paste";

/**
 * @param {{ el: any, root: ParentNode, act: (op: string, arg?: string) => Promise<any>, sync: () => void, life?: AbortSignal }} o
 *   life: ends with the frame, for an element that outlives it
 */
export function createPainter({ el, root, act, sync, life }) {
  /** @type {'off'|'once'|'sticky'} */
  let mode = "off";
  /** Set while the copy that arms the brush is in flight. */
  let copying = null;
  let stickyWanted = false;
  /** Paints run one after another. */
  let queue = Promise.resolve();
  const live = new AbortController();
  life?.addEventListener("abort", () => (live.abort(), el.removeAttribute("data-painter")), { once: true });
  const gone = () => {
    if (root.isConnected) return false;
    live.abort();
    return true;
  };

  const doc = () => el._v || el;
  const stage = () => root.querySelector(".stage");

  let note = null;
  const dismiss = () => {
    if (note) note.hidden = true;
  };
  const say = (text) => {
    const host = stage();
    if (!host) return;
    if (!note) {
      note = document.createElement("div");
      note.className = "pnt-msg";
      note.setAttribute("role", "alert");
      note.dataset.testid = "painter-message";
      host.appendChild(note);
    }
    note.textContent = text;
    note.hidden = false;
  };

  function set(next) {
    mode = next;
    if (next === "off") el.removeAttribute("data-painter");
    else el.setAttribute("data-painter", next);
    sync();
  }

  function cancel() {
    if (mode === "off") return;
    set("off");
    doc().focus({ preventScroll: true });
  }

  /** Every failure reaches the host as an `error` event. */
  function report(err) {
    el._emitError(err);
  }
  /** The engine answers a refusal in the command result (`pe`), not as a failure. */
  function refused(r) {
    if (r && r.pe) report(Object.assign(new Error(r.pe.message), { code: r.pe.code }));
  }
  // A refusal (from the brush or from Ctrl+Shift+V) ends the brush and says why.
  el.addEventListener(
    "error",
    (e) => {
      const d = e.detail;
      if (!d || typeof d.code !== "string" || !d.code.startsWith("painter_")) return;
      if (mode !== "off") set("off");
      say(d.message);
    },
    { signal: live.signal },
  );

  async function paintOnce() {
    // The selection the pointer just made has to be in the engine before it is painted.
    if (el._d && el._d.tick) await el._d.tick();
    refused(await act("cmd", PASTE));
  }

  function paint() {
    if (mode === "off" || copying) return;
    // A single paint is spent now, so a second click while this one runs paints nothing more.
    if (mode === "once") set("off");
    queue = queue.then(paintOnce).catch(report);
  }

  const { signal } = live;
  el.addEventListener(
    "pointerup",
    (e) => {
      if (gone() || e.button !== 0 || fromFrame(e)) return;
      paint();
    },
    { capture: true, signal },
  );
  // Starting a new gesture clears the last refusal.
  el.addEventListener("pointerdown", offFrame(dismiss), { capture: true, signal });
  document.addEventListener(
    "keydown",
    (e) => {
      if (gone() || e.key !== "Escape") return;
      dismiss();
      if (mode === "off") return;
      e.preventDefault();
      e.stopPropagation();
      cancel();
    },
    { capture: true, signal },
  );

  return {
    get armed() {
      return mode !== "off";
    },
    /** Button press: copy and arm; a second quick press makes it sticky; pressing while armed cancels. */
    press(detail) {
      dismiss();
      if (copying) {
        // The double-click's second press lands while the first is still copying.
        if (detail >= 2) stickyWanted = true;
        return copying;
      }
      if (mode !== "off") {
        if (detail >= 2) return set("sticky");
        return cancel();
      }
      stickyWanted = false;
      copying = (async () => {
        try {
          const r = await act("cmd", COPY);
          if (r && r.pe) {
            refused(r);
            return;
          }
        } catch (err) {
          report(err);
          return;
        } finally {
          copying = null;
        }
        set(stickyWanted ? "sticky" : "once");
      })();
      return copying;
    },
  };
}
