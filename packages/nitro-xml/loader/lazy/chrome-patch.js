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
  // The repair notice keeps its own node across a rebuild that leaves it unchanged. A press on one of its buttons
  // that straddles a rebuild would otherwise end on a removed node, and no engine sends a click then (WebKit even
  // keeps aiming the release at the removed node). Everything around it is replaced as before.
  const root = ch.getRootNode();
  const at = ch.contains(root.activeElement) && root.activeElement.dataset.a;
  const old = ch.querySelector(".rp");
  const t = document.createElement("template");
  t.innerHTML = h;
  const fresh = old && t.content.querySelector(".rp");
  if (!(fresh && fresh.outerHTML === old.outerHTML && graft(ch, t.content, old, fresh))) ch.innerHTML = h;
  // A rebuild drops keyboard focus from a chrome button (the Details toggle re-renders on every press).
  const b = at && ch.querySelector(`.rp [data-a="${at}"]`);
  b && b.focus({ preventScroll: true });
  // Ribbon, tabs, find and overlay changed (a formula-bar-only `hf` patch changes none of them).
  const host = ch.getRootNode().host;
  if (host) host.dispatchEvent(new Event("nx-chrome"));
}

/** Replace everything in `live` except `keep` (and its ancestors, whose attributes are synced) with `fresh`'s content. */
function graft(live, fresh, keep, twin) {
  const lp = [];
  const fp = [];
  for (let n = keep, m = twin; n !== live || m !== fresh; n = n.parentNode, m = m.parentNode) {
    if (!n || !m || n === live || m === fresh) return false;
    lp.push(n);
    fp.push(m);
  }
  let p = live;
  let f = fresh;
  while (lp.length) {
    const c = lp.pop();
    const g = fp.pop();
    for (const n of [...p.childNodes]) n !== c && n.remove();
    while (f.firstChild !== g) p.insertBefore(f.firstChild, c);
    while (g.nextSibling) p.appendChild(g.nextSibling);
    if (lp.length) {
      for (const a of [...c.attributes]) g.hasAttribute(a.name) || c.removeAttribute(a.name);
      for (const a of g.attributes) c.setAttribute(a.name, a.value);
    }
    p = c;
    f = g;
  }
  return true;
}
