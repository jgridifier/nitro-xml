// SPDX-License-Identifier: MIT
// Layout-driven ribbon fit, the way Office narrows a ribbon: measure the body, and while it overflows sideways step
// groups down a level, in priority order, a whole pass per level. Level 1 turns a group's large buttons into small
// icon + label stacks; level 2 drops the text labels (icons stay; every button keeps its tooltip and accessible name);
// level 3 folds the whole group into one chip whose popup (the group collapse in index.js) holds its controls.
// Nothing here knows a width: each step is kept only while `scrollWidth > clientWidth`, and every resize, tab switch
// and shown/hidden change measures again from the full layout. Lazy: loaded with the frame, never eager.

/** Level 1 to 3 rules, scoped to `data-lvl` so a group at level 0 is untouched. */
export const FIT_CSS = `
/* One body height for every Excel tab, so picking a tab never moves the grid (the tallest content is a large button). */
.ox[data-app=xlsx] .rbn{box-sizing:border-box;height:96px}
@media(pointer:coarse){.ox[data-app=xlsx] .rbn{height:104px}}
/* A narrow frame folds every group into a chip that wraps (style.js): the body takes the height the rows need. */
@container ox (max-width:720px){.ox[data-app=xlsx] .rbn{height:auto}}
/* A grid, not a wrapping flex column: its width counts every column in all engines (Firefox and WebKit size a wrapping column as one). */
.rg:is([data-lvl="1"],[data-lvl="2"]) .rr:has(>.rb.lg){display:grid;grid-auto-flow:column;grid-template-rows:repeat(3,22px);grid-auto-columns:max-content;justify-items:start;align-items:center;align-content:start;gap:1px 2px;height:68px;flex:none}
.rg:is([data-lvl="1"],[data-lvl="2"]) .rr:has(>.rb.lg)>.col2{grid-row:1/span 3}
.rg:is([data-lvl="1"],[data-lvl="2"]) .rb.lg{flex-direction:row;justify-content:flex-start;align-items:center;gap:calc(var(--sp) * 0.5);min-width:0;width:auto;height:22px;padding:0 calc(var(--sp) * 0.75) 0 calc(var(--sp) * 0.5)}
.rg:is([data-lvl="1"],[data-lvl="2"]) .rb.lg svg{width:16px;height:16px}
.rg:is([data-lvl="1"],[data-lvl="2"]) .rb.lg .ll{flex-direction:row;gap:4px}
.rg:is([data-lvl="1"],[data-lvl="2"]) .rb.lg .ll svg{width:12px;height:12px}
.rg:is([data-lvl="1"],[data-lvl="2"]) .rd{align-self:flex-start;min-width:0;line-height:22px}
/* Word's Styles gallery: two styles a row instead of four; the list still scrolls. */
.ox .rg:is([data-lvl="1"],[data-lvl="2"]) .rr:has(>.rb[data-testid="ribbon-command-styles-more"]) .col2>.r1{flex-wrap:wrap;width:158px;height:auto}
.ox .rg:is([data-lvl="1"],[data-lvl="2"]) .rr:has(>.rb[data-testid="ribbon-command-styles-more"]) .col2>.r1>.rb.sm{box-sizing:border-box;width:calc(50% - 2px);min-width:0}
/* Level 2: icons only. The label text goes; aria-label and title stay on every button (index.js btn()). */
.rg[data-lvl="2"] .rb.lg{padding:0 calc(var(--sp) * 0.5)}
.rg[data-lvl="2"] .rb.lg .lt,.rg[data-lvl="2"] .rb.wide>span{display:none}
.rg[data-lvl="2"] .ll:not(:has(svg)){display:none}
.rg[data-lvl="2"] .rb.sm.wide{width:auto;min-width:0;justify-content:center;padding:0 calc(var(--sp) * 0.5)}
/* A folded group is one large button, as in Office: its picture, its name and an arrow, with the line between groups kept. */
.rg[data-lvl="3"]{position:relative;padding-top:calc(var(--sp) * 0.25)}
.rg[data-lvl="3"] .gl{display:none}
.rg[data-lvl="3"] .rgc{all:unset;box-sizing:border-box;display:flex;flex-direction:column;align-items:center;gap:calc(var(--sp) * 0.375);min-width:54px;height:66px;padding:calc(var(--sp) * 0.5) calc(var(--sp) * 0.75) 0;border:1px solid transparent;border-radius:var(--r);font-size:var(--t-sm);white-space:nowrap;cursor:pointer;color:var(--fg)}
.rg[data-lvl="3"] .rgc>svg{width:24px;height:24px}
/* The chip's all:unset above out-ranks the frame's shared focus ring (style.js, last rule block): restate that ring with the same tokens. */
.rg[data-lvl="3"] .rgc:focus-visible{outline:2px solid var(--focus);outline-offset:-2px;box-shadow:inset 0 0 0 3px var(--fi)}
.rg[data-lvl="3"] .rgc:hover{border-color:var(--bd)}
.rg[data-lvl="3"] .rgc:hover,.rg[data-lvl="3"][data-open] .rgc{background:var(--hov)}
.rg[data-lvl="3"][data-open] .rgc{border-color:var(--acc);background:var(--sel)}
.rg[data-lvl="3"]:not([data-open]) .rr{display:none}
.rg[data-lvl="3"][data-open] .rr{display:flex;position:fixed;z-index:40;max-width:calc(100vw - 8px);flex-wrap:wrap;padding:calc(var(--sp) * 0.75);background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
`;

/** A split block (PowerPoint's Paste) keeps its shape through levels 1 and 2. */
const plain = (g) => !g.querySelector(".spl");
/** Level 1 helps a group with large buttons that can sit in a stack, and Word's Styles gallery. */
const canCompact = (g) => plain(g) && !!g.querySelector('.rr > .rb.lg, [data-testid="ribbon-command-styles-more"]');
/** Level 2 helps a group with a large button or a wide labelled dropdown (Number format) whose text can go. */
const canIconOnly = (g) => plain(g) && !!g.querySelector(".rr > .rb.lg, .rb.wide");

/**
 * @param {{ root: HTMLElement, onRefit: () => void }} o  `onRefit` runs when the levels changed (closes an open group popup).
 * @returns {{ fit: () => void, reveal: (tab: HTMLElement | null) => void }}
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
  let lastWidth = -1;
  /** The tab strip: `data-more` while tabs are cut off on the right (style.js fades that edge). */
  const strip = () => root.querySelector(".tabs [role=tablist]");
  function edge() {
    const s = strip();
    if (s) s.toggleAttribute("data-more", s.scrollWidth - s.clientWidth - s.scrollLeft > 1);
  }
  strip()?.addEventListener("scroll", edge, { passive: true });
  /** Brings a picked tab into the strip when the window is too narrow for every tab; the page itself never scrolls. */
  function reveal(tab) {
    const s = strip();
    if (!s || !tab || s.scrollWidth <= s.clientWidth) return;
    const t = tab.getBoundingClientRect();
    const b = s.getBoundingClientRect();
    if (t.left < b.left + 28) s.scrollLeft -= b.left + 28 - t.left;
    else if (t.right > b.right - 28) s.scrollLeft += t.right - b.right + 28;
  }
  function fit() {
    edge();
    const b = body();
    if (!b || b.hidden) return;
    // A group popup is open and the window is the width it was measured at: nothing to re-measure, and a pass must not
    // close the popup under the pointer (hover, focus and load-time flicker all land here).
    const open = !!root.querySelector(".rg[data-open]");
    const width = b.clientWidth;
    if (open && width === lastWidth) return;
    lastWidth = width;
    const all = groups();
    const before = all.map((g) => g.dataset.lvl || "0").join();
    // The result is what counts: a refit that lands on the same levels (a control flickering while the document
    // loads) leaves an open group popup alone.
    const done = () => {
      if (all.map((g) => g.dataset.lvl || "0").join() !== before) onRefit();
    };
    for (const g of all) delete g.dataset.lvl;
    if (containerFolded() || !b.clientWidth || !overflows(b)) return done();
    // Priority: the group a `data-co` names steps first (lowest number), as on Word's and Excel's Home, where Font stays longest; otherwise the rightmost group does.
    const order = all
      .map((g, i) => ({ g, key: g.dataset.co !== undefined ? Number(g.dataset.co) : 1000 - i }))
      .sort((x, y) => x.key - y.key)
      .map((x) => x.g);
    for (const [level, can] of [
      ["1", canCompact],
      ["2", canIconOnly],
      ["3", () => true],
    ]) {
      for (const g of order) {
        if (!can(g)) continue;
        g.dataset.lvl = level;
        if (!overflows(b)) return done();
      }
    }
    done();
  }
  return { fit, reveal };
}
