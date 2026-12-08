// SPDX-License-Identifier: MIT
// Track Changes host API (#628): sends the author and mode to the edit session once it is ready.

export function apply(el) {
  if (!el._tkL) {
    el._tkL = 1;
    // A host may set trackChanges / reviewAuthor before the document is ready.
    el.addEventListener("nitro-parse-complete", () => (el._tc !== undefined || el._ra) && apply(el));
  }
  const d = el._d;
  if (el._readonly || !d) return;
  (d.whenEditReady ? d.whenEditReady() : Promise.resolve())
    .then(async () => {
      await el.shellAction("cmd", "review.author=" + el.reviewAuthor);
      // Unset means "whatever the file says" (w:trackRevisions), so leave the engine's mode alone.
      if (el._tc !== undefined) await el.shellAction("cmd", el._tc ? "review.track-on" : "review.track-off");
      el.dispatchEvent(new CustomEvent("nitro-track-changes", { detail: { on: !!el._tc, author: el.reviewAuthor }, bubbles: true }));
    })
    .catch((e) => el._emitError(e));
}

/** The ribbon's toggle: this document only, not a host override (#1073). */
export function toggle(el) {
  el._tc = !el._tc;
  apply(el);
}
