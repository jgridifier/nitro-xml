// SPDX-License-Identifier: MIT
// Word Styles gallery (#928). The engine decides which styles are quick styles and how each one
// previews; this module only fetches that list and shapes it into ribbon tiles. Lazy: loaded by
// index.js after the document parses, never on the eager budget.

/** Tiles per gallery row; the ribbon group stacks rows vertically. */
const PER_ROW = 4;

/**
 * Read-only worker query for the quick-style list (never marks the document dirty). Resolves to
 * the engine's array, or `null` when the engine has no paragraph style catalog. Rejections are
 * real failures and reach the caller, which reports them on the element.
 */
export async function readQuickStyles(el) {
  const d = el.document;
  d._events.flushNow();
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "quick-styles", arg: "" }));
  const body = JSON.parse(msg.result);
  return Array.isArray(body.styles) ? body.styles : null;
}

/**
 * Test id of a quick-style tile. Normal, Title and Heading 1-3 keep the documented host contract
 * (`ribbon-command-home.style-normal`, `-title`, `-heading-1` to `-heading-3`) whatever the
 * document's style ids are; they are found by the style's name or, failing that, its Word id.
 * Every other style is `style-<styleId>`.
 */
function tileTestId(s) {
  const builtin = /^(normal|title|heading-[123])$/;
  const byName = String(s.name).toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
  const byId = String(s.id).toLowerCase().replace(/^heading([123])$/, "heading-$1");
  const key = builtin.test(byName) ? byName : builtin.test(byId) ? byId : "";
  return key ? "home.style-" + key : "style-" + s.id;
}

/**
 * Gallery rows for the engine's list. Each tile runs `home.style-apply=<styleId>` through the
 * command path, so the engine applies the style with undo. Keys are unique per tile.
 */
export function quickStyleRows(list) {
  const tiles = list.map((s, i) => ({
    k: `Home:style:${i}`,
    o: "cmd",
    a: "home.style-apply=" + s.id,
    tid: tileTestId(s),
    sid: s.id,
    l: s.name,
    t: s.name,
    gal: "quick",
    pf: s.previewFontFamily,
    ps: s.previewSizePt,
    b: s.bold === true,
  }));
  const rows = [];
  for (let i = 0; i < tiles.length; i += PER_ROW) rows.push(tiles.slice(i, i + PER_ROW));
  return rows;
}

/** The arrow beside the gallery: every quick style by name, the caret's one ticked. */
export function moreStyles(list) {
  const m = list.map((s, i) => ({ k: `Home:style-more:${i}`, c: "home.style-apply=" + s.id, l: s.name, t: s.name, tid: "style-more-" + s.id, chk: "pstyle", v: s.id }));
  return { k: "Home:style-more", i: "chevDown", l: "", t: "More styles", tid: "styles-more", arr: 1, m };
}

/** Previews each tile in its own font, size and weight, from the engine fields only. */
export function previewStyles(root, byKey) {
  for (const b of root.querySelectorAll(".rb[data-k]")) {
    const x = byKey.get(b.dataset.k);
    if (!x || !x.gal || !x.tid) continue;
    const span = b.querySelector("span");
    if (!span) continue;
    if (typeof x.pf === "string") span.style.fontFamily = x.pf;
    // A tile is one line high: a title shows its face and weight, not its size.
    if (Number.isFinite(x.ps)) span.style.fontSize = Math.min(x.ps, 10.5) + "pt";
    if (x.b) span.style.fontWeight = "700";
  }
}

/**
 * Marks the quick-style tile whose styleId is the caret paragraph's style (`aria-pressed`), so the
 * gallery follows the caret like Word. `styleId` is null when the ribbon has no caret yet: every
 * tile then reads unpressed. Runs from the ribbon's own state sync, never on a timer of its own.
 */
export function markCurrentStyle(root, byKey, styleId) {
  for (const b of root.querySelectorAll(".rb.g-quick[data-k]")) {
    const x = byKey.get(b.dataset.k);
    const on = styleId != null && !!x && x.sid === styleId;
    const was = b.getAttribute("aria-pressed") === "true";
    b.setAttribute("aria-pressed", String(on));
    // The gallery shows two rows: scroll the caret's style into them (never the page).
    const box = on && !was && b.closest(".col2");
    if (box && box.scrollHeight > box.clientHeight) box.scrollTop = b.closest(".r1").offsetTop - box.offsetTop;
  }
}
