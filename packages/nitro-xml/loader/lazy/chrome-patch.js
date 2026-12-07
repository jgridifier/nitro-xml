// SPDX-License-Identifier: MIT
/** Patch `.chrome` from a full `h` or formula-only `hf` edit payload; a full one tells the frame with `nx-chrome`. */

export function applyChromePatch(ch, patch) {
  if (!ch || !patch) return;
  const hf = patch.hf;
  if (hf != null) {
    const x = ch.querySelector(".xfb");
    if (x) x.outerHTML = hf;
    else ch.insertAdjacentHTML("afterbegin", hf);
    return;
  }
  const h = patch.h;
  if (h == null) return;
  // A rebuild drops keyboard focus from a chrome button (the repair notice's Details toggle re-renders on every
  // press): put it back on the same action.
  const root = ch.getRootNode();
  const at = ch.contains(root.activeElement) && root.activeElement.dataset.a;
  ch.innerHTML = h;
  const b = at && ch.querySelector(`.rp [data-a="${at}"]`);
  b && b.focus({ preventScroll: true });
  // Ribbon, tabs, find and overlay changed (a formula-bar-only `hf` patch changes none of them).
  const host = ch.getRootNode().host;
  if (host) host.dispatchEvent(new Event("nx-chrome"));
}
