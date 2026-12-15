// SPDX-License-Identifier: MIT
// Turns on editing for a long deck without stopping it (#1399). Turning on editing used to parse every slide in
// one go right after the first paint, seconds for a few thousand slides, while the worker answered nothing: the
// person could not change slides or scroll. Now the worker parses the deck in short slices (the slide on screen
// and its neighbours first) between its other messages, and turns editing on when the deck is ready. A big
// workbook does the same: the second, full read of its sheets that editing needs goes in slices of rows.
//
// The person never waits longer than before: a press on the page, typing or any edit that arrives before the
// warm-up is done finishes it at once (what used to happen anyway) and is then handled with editing on. Scrolling,
// moving the pointer and read-only questions to the worker go on as they are, so the deck stays responsive.
import { warmStep } from "./frame-build.js";

const SLICE_MS = 8;
// Event batch layout (events.js): u16 version, u16 count, then per event a 12-byte header (kind first) and a
// payload whose size depends on the kind. A pointer's type is the byte after its x and y; 0 is a press.
const PAYLOAD = { 1: 4, 2: 12, 3: 16, 4: 12, 5: 8, 6: 12 };
function wantsEditing(bytes) {
  try {
    const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    const n = u8[2] | (u8[3] << 8);
    for (let i = 0, o = 4; i < n && o < u8.length; i++) {
      const kind = u8[o];
      if (kind === 1 || kind === 5) return true;
      if (kind === 2 && u8[o + 20] === 0) return true;
      if (!PAYLOAD[kind]) return true;
      o += 12 + PAYLOAD[kind];
    }
    return false;
  } catch {
    return true;
  }
}
/**
 * Lets the worker drop `edit-now` (the page's "turn editing on now") and see each message before it is handled.
 * Installed once per worker and kept: an `edit-now` that crosses the finished warm-up is then dropped, not reported
 * as an unknown message.
 */
function filter(w) {
  if (w._nxWarmFilter) return;
  w._nxWarmFilter = 1;
  const own = w.onmessage;
  w.onmessage = (ev) => {
    const m = (ev && ev.data) || {};
    if (w._editWarmSee) w._editWarmSee(m);
    if (m.type !== "edit-now") return own.call(w, ev);
  };
}

/** Warm `handle` in slices; `unlock()` runs once, when the deck is ready or the person acts first. */
export function startEditWarm(handle, w, unlock) {
  let done = false;
  // Slices yield through a message port: a chain of setTimeout(0) is held back about 4 ms a step, which added a
  // third to the warm-up's length for nothing.
  const ch = typeof MessageChannel === "function" ? new MessageChannel() : null;
  const next = ch ? () => ch.port2.postMessage(0) : () => setTimeout(slice, 0);
  const stop = () => {
    done = true;
    w._editWarm = 0;
    w._editWarmSee = null;
    if (ch) ch.port1.close();
  };
  const finish = () => {
    if (done) return;
    stop();
    // A replaced document (a new open freed this handle) has nothing to unlock.
    if (handle.__wbg_ptr === 0) return;
    // Reported like any other worker failure.
    Promise.resolve()
      .then(unlock)
      .catch((e) => w.postMessage({ type: "error", code: e && e.code, message: (e && e.message) || String(e) }));
  };
  filter(w);
  w._editWarm = 1;
  w._editWarmSee = (m) => {
    if (m.type === "open" || m.type === "dispose") stop();
    else if (m.type === "edit-now" || m.type === "editor-key" || m.type === "apply-edit" || m.type === "save") finish();
    else if (m.type === "events" && m.bytes && wantsEditing(m.bytes)) finish();
  };
  // The page may now ask for editing at once (`edit-now`) instead of waiting for the warm-up.
  w.postMessage({ type: "ew" });
  const slice = () => {
    if (done) return;
    if (handle.__wbg_ptr === 0) return stop();
    // A failure here comes back from turning editing on, where it is reported.
    if (warmStep(handle, SLICE_MS) === -1) finish();
    else next();
  };
  if (ch) ch.port1.onmessage = slice;
  next();
}
