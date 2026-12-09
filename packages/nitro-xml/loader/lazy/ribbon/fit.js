// SPDX-License-Identifier: MIT
// Layout-driven ribbon fit, the way Office narrows a ribbon: measure the body, and while it overflows sideways step
// one group down a level, in priority order. Level 1 turns a group's large buttons into small icon + label stacks;
// level 2 folds the whole group into one chip whose popup (the group collapse in index.js) holds its controls.
// Nothing here knows a width: each step is kept only while `scrollWidth > clientWidth`, and every resize, tab switch
// and shown/hidden change measures again from the full layout. Lazy: loaded with the frame, never eager.

/** Level 1 and 2 rules, scoped to `data-lvl` so a group at level 0 is untouched. */
export const FIT_CSS = `
/* One body height for every Excel tab, so picking a tab never moves the grid (the tallest content is a large button). */
.ox[data-app=xlsx] .rbn{box-sizing:border-box;height:96px}
@media(pointer:coarse){.ox[data-app=xlsx] .rbn{height:104px}}
/* A narrow frame folds every group into a chip that wraps (style.js): the body takes the height the rows need. */
@container ox (max-width:900px){.ox[data-app=xlsx] .rbn{height:auto}}
.rg[data-lvl="1"] .rr{flex-flow:column wrap;align-content:flex-start;align-items:flex-start;gap:1px 2px;height:68px;flex:none}
.rg[data-lvl="1"] .rb.lg{flex-direction:row;justify-content:flex-start;align-items:center;gap:calc(var(--sp) * 0.5);min-width:0;width:auto;height:22px;padding:0 calc(var(--sp) * 0.75) 0 calc(var(--sp) * 0.5)}
.rg[data-lvl="1"] .rb.lg svg{width:16px;height:16px}
.rg[data-lvl="1"] .rd{align-self:flex-start;min-width:0;line-height:22px}
.rg[data-lvl="2"]{position:relative;justify-content:center;padding:0 calc(var(--sp) * 0.5);border-right:0}
.rg[data-lvl="2"] .gl{display:none}
.rg[data-lvl="2"] .rgc{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:calc(var(--sp) * 0.5);height:32px;padding:0 var(--sp) 0 calc(var(--sp) * 1.25);border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);font-size:var(--t-sm);white-space:nowrap;cursor:pointer;color:var(--fg)}
.rg[data-lvl="2"] .rgc svg{width:12px;height:12px}
/* The chip's all:unset above out-ranks the frame's shared focus ring (style.js, last rule block): restate that ring with the same tokens. */
.rg[data-lvl="2"] .rgc:focus-visible{outline:2px solid var(--focus);outline-offset:-2px;box-shadow:inset 0 0 0 3px var(--fi)}
.rg[data-lvl="2"] .rgc:hover,.rg[data-lvl="2"][data-open] .rgc{background:var(--hov)}
.rg[data-lvl="2"][data-open] .rgc{border-color:var(--acc);background:var(--sel)}
.rg[data-lvl="2"]:not([data-open]) .rr{display:none}
.rg[data-lvl="2"][data-open] .rr{display:flex;position:fixed;z-index:40;max-width:calc(100vw - 8px);flex-wrap:wrap;padding:calc(var(--sp) * 0.75);background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
`;

/** Level 1 only helps a group with large buttons that can sit in a stack; a split block (PowerPoint's Paste) keeps its shape. */
const canCompact = (g) => !!g.querySelector(".rr > .rb.lg") && !g.querySelector(".spl");

/**
 * @param {{ root: HTMLElement, onRefit: () => void }} o  `onRefit` runs before each pass (closes an open group popup).
 * @returns {{ fit: () => void }}
 */
export function attachRibbonFit({ root, onRefit }) {
  const body = () => root.querySelector(".rbn");
  const groups = () => [...root.querySelectorAll(".rbn-in .rg:not([hidden])")];
  const overflows = (b) => b.scrollWidth > b.clientWidth;
  /** The narrow-frame container query already folds every group into a chip; the fit stays out of its way. */
  const containerFolded = () => {
    const c = root.querySelector(".rbn .rgc");
    return !!c && getComputedStyle(c).display !== "none";
  };
  function fit() {
    const b = body();
    if (!b || b.hidden) return;
    const all = groups();
    const before = all.map((g) => g.dataset.lvl || "0").join();
    // The result is what counts: a refit that lands on the same levels (a control flickering while the document
    // loads) leaves an open group popup alone.
    const done = () => {
      if (all.map((g) => g.dataset.lvl || "0").join() !== before) onRefit();
    };
    for (const g of all) delete g.dataset.lvl;
    if (containerFolded() || !b.clientWidth || !overflows(b)) return done();
    // Priority: the group a `data-co` names folds first (lowest number); otherwise the rightmost group does.
    const order = all
      .map((g, i) => ({ g, key: g.dataset.co !== undefined ? Number(g.dataset.co) : 1000 - i }))
      .sort((x, y) => x.key - y.key)
      .map((x) => x.g);
    for (const g of order) {
      if (!canCompact(g)) continue;
      g.dataset.lvl = "1";
      if (!overflows(b)) return done();
    }
    for (const g of order) {
      g.dataset.lvl = "2";
      if (!overflows(b)) return done();
    }
    done();
  }
  return { fit };
}
