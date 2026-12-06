// SPDX-License-Identifier: MIT
// Save that first lets every a:spAutoFit text box finish its post-edit refit, so the bytes carry the
// measured a:ext/@cy. The shown slide is driven by plain ticks; a slide that is not shown is
// measured by painting it into a hidden, sized clone of the slide root with the same renderer and
// the same ScrollHeight read. Progress (pending or commit count changing) resets the bound.
const LIMIT = 32;
const stuck = () => Object.assign(new Error("save: autofit refit did not settle"), { code: "refit_unsettled" });

/** `r` is the first `saved` reply; returns the first reply that carries bytes. */
export async function settle(doc, r) {
  let sig = "", still = 0;
  while (r.rp || r.rs) {
    const s = `${r.rp}:${r.rs}:${r.rc}`;
    still = s === sig ? still + 1 : 0;
    sig = s;
    if (still >= LIMIT) throw stuck();
    if (r.rp) await doc.tick();
    else await measureHidden(doc, r.rs.split(",").map(Number));
    r = await doc._request("saved", () => {
      doc._worker.postMessage({ type: "save" });
    });
  }
  return r;
}

// Raw shell action: the document's shellAction wrapper repaints, and a measurement must not.
async function sa(doc, op, arg) {
  const msg = await doc._request("sa", () => {
    doc._worker.postMessage({ type: "sa", op, arg });
  });
  return JSON.parse(msg.result);
}

async function measureHidden(doc, slides) {
  const live = doc._root, nodes = doc._nodes;
  const ghost = live.cloneNode(false);
  ghost.style.cssText += `;position:fixed;left:-99999px;top:0;visibility:hidden;pointer-events:none;width:${live.offsetWidth}px;height:${live.offsetHeight}px`;
  live.parentNode.appendChild(ghost);
  try {
    for (const k of slides) {
      await doc._flushPendingLayout();
      doc._root = ghost;
      doc._nodes = new Map();
      let sig = "", still = 0;
      for (;;) {
        const m = await sa(doc, "pptx-measure-slide", String(k));
        if (!m.p) break;
        const s = `${m.p}:${m.c}`;
        still = s === sig ? still + 1 : 0;
        sig = s;
        if (still >= LIMIT) throw stuck();
        await doc.tick();
      }
      await doc._flushPendingLayout();
    }
  } finally {
    doc._root = live;
    doc._nodes = nodes;
    ghost.remove();
    await sa(doc, "pptx-measure-slide", "");
    await doc.tick();
  }
}
