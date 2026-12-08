// SPDX-License-Identifier: MIT
// Async clipboard write for Copy / Cut. A refused write (permission policy, no user activation, an insecure
// context) is reported as `clipboard_denied` through the element's error event and `nitro-error`; the in-page
// `nitro-copy` event the caller fires does not depend on it.

/** Write `text` to the system clipboard; a failure is reported once and never thrown. */
export function copyText(el, text) {
  const cb = typeof navigator !== "undefined" && navigator.clipboard;
  if (!cb || !cb.writeText) return;
  const fail = (e) => el._emitError(Object.assign(new Error(`Copy to the clipboard failed: ${(e && e.message) || e}`), { code: "clipboard_denied", cause: e }));
  try {
    cb.writeText(text).catch(fail);
  } catch (e) {
    fail(e);
  }
}
