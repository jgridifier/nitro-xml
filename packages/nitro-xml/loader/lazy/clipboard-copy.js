// SPDX-License-Identifier: MIT
// Async clipboard write for Copy / Cut. A refused write (permission policy, no user activation) is reported as
// `clipboard_denied`, a missing API (insecure context) as `clipboard_unavailable`, both through the element's error
// event and `nitro-error`; nothing throws. The result tells Cut whether the text is safely on the clipboard.

/**
 * Write `text` to the system clipboard. Resolves true when written, false when the failure was reported. `html` (a
 * promise of it, or of null) goes beside the text for programs that take formatting; a browser that will not take it
 * gets the text alone.
 */
export async function copyText(el, text, html) {
  const cb = typeof navigator !== "undefined" && navigator.clipboard;
  const fail = (code, what, cause) => {
    el._emitError(Object.assign(new Error(`Copy to the clipboard failed: ${what}`), { code, cause }));
    return false;
  };
  if (html && cb && cb.write && typeof ClipboardItem !== "undefined") {
    const as = (type) => (body) => new Blob([body], { type });
    // The item is made at once and filled in later: a browser takes a write only while the key press is still fresh.
    const rich = html.then((h) => (h ? as("text/html")(h) : Promise.reject(new Error("no HTML"))));
    rich.catch(() => {}); // `write` below answers for it
    try {
      await cb.write([new ClipboardItem({ "text/plain": Promise.resolve(as("text/plain")(text)), "text/html": rich })]);
      return true;
    } catch {
      // Not taken with its HTML: the text alone is tried below, and a refusal of that is reported.
    }
  }
  if (!cb || !cb.writeText) return fail("clipboard_unavailable", "the clipboard is not available here (needs a secure context)");
  try {
    await cb.writeText(text);
    return true;
  } catch (e) {
    return fail("clipboard_denied", (e && e.message) || String(e), e);
  }
}

/**
 * Copy / Cut of selected text that lives only on the system clipboard. `nitro-copy` fires whether or not the write
 * worked (the host may take the text itself; the failure is reported). `remove` (Cut's delete) runs only once the
 * text is safely on the clipboard, so a refused write never loses the user's text.
 */
export async function copyOrCut(el, text, remove, html) {
  const copied = await copyText(el, text, html);
  el.dispatchEvent(new CustomEvent("nitro-copy", { detail: text, bubbles: true }));
  if (remove && copied) await remove();
  return copied;
}
