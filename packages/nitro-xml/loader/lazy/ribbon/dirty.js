// Unsaved-changes tracking for an editable viewer element. The engine names the document state its
// undo history is at (`editPosition`): every edit, merge of typing steps and redo moves it, an undo
// lands back on an earlier value, and view-only changes (zoom, selection, active sheet or slide, review
// display) never move it. Unsaved changes are "position now != position at the last save". That makes
// the answer exact (undo back to the saved state reads clean, as in Word) and cheap: the document is
// never serialised to find out, so a large workbook's commit queue is not stalled behind a probe.
// A save reports the position it serialised at (`ep` on the worker's reply), keyed by its bytes.

// A query belongs to the document (the worker handle `el._d`) it was asked of. If that document is replaced or
// disposed while the query is in flight, its answer, or its "document disposed" rejection, is stale: it is dropped
// and never applied to, or reported against, the document that replaced it (null). A failure on the live document is
// reported and returned as FAILED: the state of the document is then unknown, which is never "no changes".
const FAILED = Symbol("failed");
async function position(el, onError) {
  const d = el._d;
  if (!d || !d._worker || !d._request) return null;
  const stale = () => el._d !== d || !d._worker;
  try {
    const msg = await d._request("edit-pos", () => d._worker.postMessage({ type: "edit-pos" }));
    if (stale()) return null;
    if (!msg || typeof msg.ep !== "number") throw new Error("unsaved-changes: the worker sent no edit position");
    return msg.ep;
  } catch (e) {
    if (stale()) return null;
    onError(e);
    return FAILED;
  }
}

/**
 * Re-check every unsaved-changes tracker on the element (the host's and the frame's). For edits that bypass the
 * key, clipboard and pointer events the trackers listen to, such as a header drag.
 * @param {HTMLElement} el
 */
export function markEdited(el) {
  for (const touch of el._dirtyTouch || []) touch();
}

// Every reply that may have edited the document touches the tracker, so an edit whose key or pointer event fired
// before the worker had been sent the work (a loaded main thread) is still seen once it has been applied.
// A `saved` reply carrying bytes also records the position they were made at, keyed by those bytes.
const MUTATING_REPLY = new Set(["mut-frame", "editor-key", "apply-edit", "sa"]);
function onMutation(el, touch) {
  const d = el._d;
  if (!d) return;
  if (!d._mutationTouches) {
    d._mutationTouches = new Set();
    d._savedPositions ||= new WeakMap();
    // The class method is looked up on every message, not captured: a prototype patch installed later still applies.
    const proto = Object.getPrototypeOf(d);
    d._onMessage = function (msg) {
      if (msg && msg.type === "saved" && msg.bytes) this._savedPositions.set(msg.bytes, msg.ep);
      proto._onMessage.call(this, msg);
      if (msg && MUTATING_REPLY.has(msg.type)) for (const t of this._mutationTouches) t();
    };
  }
  d._mutationTouches.add(touch);
}

/**
 * @param {(e: unknown) => void} onError a failed position query or an unmatched save; the state stays as it was
 * @returns {{ readonly dirty: boolean, rebase(silent?: boolean): Promise<void>, pause(): void, force(): void, touch(): void, saved(bytes: Uint8Array): void, destroy(): void }}
 */
export function trackDirty(el, onChange, onEdit, onError) {
  const fail = (e) => (onError || ((x) => el._emitError(x)))(e);
  let base = null;
  let seen = null;
  let dirty = false;
  let timer = 0;
  let live = true;
  let forced = false;
  let generation = 0;
  const set = (v) => {
    if (v !== dirty) onChange((dirty = v));
  };
  let asking = false;
  async function check() {
    const current = generation;
    asking = true;
    const now = await position(el, fail).finally(() => (asking = false));
    // A forced (repaired, or baseline-less) document stays unsaved whatever the position says, but its edits are still
    // reported: `onEdit` is how a mouse drag reaches the frame's Undo button.
    if (current !== generation || !live || now == null || (base == null && !forced)) return;
    // The read failed (already reported): whether the document changed is unknown, so it reads as changed.
    if (now === FAILED) return set(true);
    const edited = seen != null && now !== seen;
    seen = now;
    if (!forced) set(now !== base);
    if (onEdit) onEdit(edited);
  }
  const touch = () => {
    clearTimeout(timer);
    timer = setTimeout(check, 350);
  };
  // The engine has just answered a key, paste or command that may have edited: while the file reads unchanged, ask for
  // its position now, so the first edit shows at once, as in PowerPoint. The question is one counter read, and it is
  // not asked again while one is out. Later edits (the file already reads changed) and undo back onto the saved state
  // keep the debounce above.
  const mutated = () => {
    touch();
    if (!dirty && !asking && base != null) void check();
  };
  // Typed edits go through the element's key handler, so listen for key and clipboard activity too.
  const evs = ["keyup", "input", "paste", "cut", "pointerup"];
  for (const e of evs) el.addEventListener(e, touch);
  (el._dirtyTouch ||= new Set()).add(touch);
  onMutation(el, mutated);
  return {
    get dirty() {
      return dirty;
    },
    pause() {
      clearTimeout(timer);
      generation++;
      base = seen = null;
    },
    async rebase(silent = false) {
      clearTimeout(timer);
      const current = ++generation;
      forced = false;
      onMutation(el, mutated);
      // The baseline is where the document stood when it opened (or was last saved), as the worker told then. Asking now
      // would name the state after any edit made while the page was still wiring up (the first edit would read as the
      // saved state, and the document as clean for the whole session).
      const known = el._d && el._d._basePos;
      const next = typeof known === "number" ? known : await position(el, fail);
      if (!live || current !== generation) return;
      if (next === FAILED) {
        // No baseline to compare with: unsaved until a save gives one.
        forced = true;
        return set(true);
      }
      base = seen = next;
      if (silent) dirty = false;
      else set(false);
      // Edits made before the baseline was in place are found by one read now.
      if (typeof known === "number") void check();
    },
    force() {
      forced = true;
      set(true);
    },
    touch,
    saved(bytes) {
      const at = el._d && el._d._savedPositions && el._d._savedPositions.get(bytes);
      if (typeof at !== "number") return fail(new Error("unsaved-changes: saved bytes did not come from this document's save"));
      forced = false;
      base = seen = at;
      el._d._basePos = at;
      set(false);
    },
    destroy() {
      live = false;
      clearTimeout(timer);
      el._dirtyTouch.delete(touch);
      if (el._d && el._d._mutationTouches) el._d._mutationTouches.delete(mutated);
      for (const e of evs) el.removeEventListener(e, touch);
    },
  };
}
