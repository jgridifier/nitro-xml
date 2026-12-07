// SPDX-License-Identifier: MIT
// nitro-repaired. The shell's repair notice (Rust chrome) carries the notes as JSON in `data-repair`; this
// turns them into one bubbling event per batch and marks the document changed when saving writes a
// repaired package (Office also treats a repaired file as needing a save).
export function announce(ch) {
  const bar = ch.querySelector("[data-repair]");
  const el = bar && ch.getRootNode().host;
  if (!el) return;
  let all;
  try {
    all = JSON.parse(bar.dataset.repair);
  } catch (e) {
    const err = Object.assign(new Error(`nitro-repaired: ${e && e.message}`), { code: "repair_notes_invalid", cause: e });
    el.dispatchEvent(new CustomEvent("error", { detail: err, bubbles: true, composed: true }));
    return;
  }
  const seen = el._rpn || 0;
  if (all.length <= seen) return;
  el._rpn = all.length;
  if (bar.hasAttribute("data-repair-save")) {
    el._rpd = true;
    if (el._dT) el._dT.force();
  }
  el.dispatchEvent(new CustomEvent("nitro-repaired", { detail: { notes: all.slice(seen) }, bubbles: true, composed: true }));
}
