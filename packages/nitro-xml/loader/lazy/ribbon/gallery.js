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
 * Gallery rows for the engine's list. Each tile runs `home.style-apply=<styleId>` through the
 * command path, so the engine applies the style with undo. Keys are unique per tile.
 */
export function quickStyleRows(list) {
  const tiles = list.map((s, i) => ({
    k: `Home:style:${i}`,
    o: "cmd",
    a: "home.style-apply=" + s.id,
    tid: "style-" + s.id,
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

/** Previews each tile in its own font, size and weight, from the engine fields only. */
export function previewStyles(root, byKey) {
  for (const b of root.querySelectorAll(".rb[data-k]")) {
    const x = byKey.get(b.dataset.k);
    if (!x || !x.gal || !x.tid) continue;
    const span = b.querySelector("span");
    if (!span) continue;
    if (typeof x.pf === "string") span.style.fontFamily = x.pf;
    if (Number.isFinite(x.ps)) span.style.fontSize = x.ps + "pt";
    if (x.b) span.style.fontWeight = "700";
  }
}
