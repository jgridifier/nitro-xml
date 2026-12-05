// SPDX-License-Identifier: MIT
// Unsaved-changes tracking for an editable viewer element. The engine has no "modified" flag, so
// the frame compares the serialised workbook against a baseline (bytes at open, then at each save).
// Unedited documents serialise to their original bytes, so the compare is exact and cheap.
// The probe asks the worker for a save directly (not `WorkerDocument.save`) so it never touches the
// crash-recovery journal's last-good-save blob.
const fnv = (u8) => {
  let h = 2166136261;
  for (let i = 0; i < u8.length; i++) h = Math.imul(h ^ u8[i], 16777619) >>> 0;
  return h + ":" + u8.length;
};

async function peek(el) {
  const d = el._d;
  if (!d || !d._worker || !d._request) return null;
  try {
    const msg = await d._request("saved", () => d._worker.postMessage({ type: "save" }));
    return msg && msg.bytes ? fnv(new Uint8Array(msg.bytes)) : null;
  } catch {
    return null;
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

/** @returns {{ rebase(silent?: boolean): Promise<void>, pause(): void, force(): void, touch(): void, saved(bytes: Uint8Array): void, destroy(): void }} */
export function trackDirty(el, onChange, onEdit) {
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
  async function check() {
    const current = generation;
    const now = await peek(el);
    if (current !== generation || !live || forced || now == null || base == null) return;
    const edited = seen != null && now !== seen;
    seen = now;
    set(now !== base);
    if (onEdit) onEdit(edited);
  }
  const touch = () => {
    clearTimeout(timer);
    timer = setTimeout(check, 350);
  };
  // Typed edits go through the element's key handler, so listen for key and clipboard activity too.
  const evs = ["keyup", "input", "paste", "cut", "pointerup"];
  for (const e of evs) el.addEventListener(e, touch);
  (el._dirtyTouch ||= new Set()).add(touch);
  return {
    pause() {
      clearTimeout(timer);
      generation++;
      base = seen = null;
    },
    async rebase(silent = false) {
      clearTimeout(timer);
      const current = ++generation;
      forced = false;
      const next = await peek(el);
      if (!live || current !== generation) return;
      base = seen = next;
      if (silent) dirty = false;
      else set(false);
    },
    force() {
      forced = true;
      set(true);
    },
    touch,
    saved(bytes) {
      forced = false;
      base = seen = fnv(new Uint8Array(bytes));
      set(false);
    },
    destroy() {
      live = false;
      clearTimeout(timer);
      el._dirtyTouch.delete(touch);
      for (const e of evs) el.removeEventListener(e, touch);
    },
  };
}
