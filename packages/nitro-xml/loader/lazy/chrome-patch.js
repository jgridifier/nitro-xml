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
  ch.innerHTML = h;
  // Ribbon, tabs, find and overlay changed (a formula-bar-only `hf` patch changes none of them).
  const host = ch.getRootNode().host;
  if (host) host.dispatchEvent(new Event("nx-chrome"));
}
