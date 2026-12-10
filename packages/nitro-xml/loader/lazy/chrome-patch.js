// SPDX-License-Identifier: MIT
/** Patch `.chrome` from a full `h` or formula-only `hf` edit payload; a full one tells the frame with `nx-chrome`. */

export function applyChromePatch(ch, patch) {
  if (!ch || !patch) return;
  // `answerOrder` is the order the engine answered in (wp.js). Chrome is painted after awaits, so an older answer can reach
  // here after a newer one; it describes a selection the newer answer already replaced, so it is dropped, never applied.
  if (patch.answerOrder != null) {
    if (patch.answerOrder < (ch._nxChromeAnswerOrder | 0)) return;
    ch._nxChromeAnswerOrder = patch.answerOrder;
  }
  const hf = patch.hf;
  if (hf != null) {
    const x = ch.querySelector(".xfb");
    if (!x) return void ch.insertAdjacentHTML("afterbegin", hf);
    const t = document.createElement("template");
    t.innerHTML = hf;
    const fx = t.content.firstElementChild;
    const live = focusedIn(x);
    const twin = live && fx && twinOf(x, fx, live);
    if (!twin) return void (x.outerHTML = hf);
    // Replacing the node under the caret blurs it in every engine (the Name Box would lose what is being typed).
    syncAttrs(x, fx);
    graft(x, fx, live, twin);
    syncFocused(live, twin);
    return;
  }
  const h = patch.h;
  if (h == null) return;
  // The repair notice keeps its own node across a rebuild that leaves it unchanged. A press on one of its buttons
  // that straddles a rebuild would otherwise end on a removed node, and no engine sends a click then (WebKit even
  // keeps aiming the release at the removed node). Everything around it is replaced as before.
  const root = ch.getRootNode();
  const t = document.createElement("template");
  t.innerHTML = h;
  const focused = focusedIn(ch.querySelector(".xfb"));
  const ftwin = focused && twinOf(ch, t.content, focused);
  if (ftwin) {
    graft(ch, t.content, focused, ftwin);
    syncFocused(focused, ftwin);
    const host = root.host;
    if (host) host.dispatchEvent(new Event("nx-chrome"));
    return;
  }
  const at = ch.contains(root.activeElement) && root.activeElement.dataset.a;
  const old = ch.querySelector(".rp");
  const fresh = old && t.content.querySelector(".rp");
  if (!(fresh && fresh.outerHTML === old.outerHTML && graft(ch, t.content, old, fresh))) ch.innerHTML = h;
  // A rebuild drops keyboard focus from a chrome button (the Details toggle re-renders on every press).
  const b = at && ch.querySelector(`.rp [data-a="${at}"]`);
  b && b.focus({ preventScroll: true });
  // Ribbon, tabs, find and overlay changed (a formula-bar-only `hf` patch changes none of them).
  const host = ch.getRootNode().host;
  if (host) host.dispatchEvent(new Event("nx-chrome"));
}

/** The element holding keyboard focus when it sits inside `within` (the formula bar), else null. */
function focusedIn(within) {
  const a = within && within.getRootNode().activeElement;
  return a && within.contains(a) ? a : null;
}

/** The node in `fresh` at the same child-index path from its root as `node` has from `live`, when it is the same kind of element. */
function twinOf(live, fresh, node) {
  const path = [];
  for (let n = node; n !== live; n = n.parentNode) {
    if (!n || !n.parentNode) return null;
    path.push(Array.prototype.indexOf.call(n.parentNode.childNodes, n));
  }
  let m = fresh;
  while (path.length && m) m = m.childNodes[path.pop()];
  return m && m.localName === node.localName && m.className === node.className ? m : null;
}

function syncAttrs(to, from) {
  for (const a of [...to.attributes]) from.hasAttribute(a.name) || to.removeAttribute(a.name);
  for (const a of from.attributes) a.name === "value" && to.localName === "input" || to.setAttribute(a.name, a.value);
}

/** A kept field is the person's while they type (an input's value and selection); anything else is engine text. */
function syncFocused(live, twin) {
  if (/^(input|textarea|select)$/.test(live.localName)) {
    // The text is theirs; the attributes (the Name Box's data-addr / data-name) are the engine's.
    live.localName === "input" && syncAttrs(live, twin);
    return;
  }
  syncAttrs(live, twin);
  live.replaceChildren(...twin.childNodes);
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
