// SPDX-License-Identifier: MIT
/**
 * Outline-aware WorkerDocument tick body.
 * Loaded on first tick via dynamic import (cached); glyph-outline.js loads only
 * when outlineCount > 0.
 */
import { applyCommandBuffer } from "../apply.js";
import { fillMeasureWidths } from "../measure.js";
import { applyChromePatch } from "./chrome-patch.js";
import { reportTick, tickPainted, tickReported } from "./tick-report.js";

export async function tickBody(doc) {
  if (!doc.constructor._nxPark) {
    const { patch } = await import("./wp.js");
    patch(doc.constructor);
  }
  // Editable open: wait for worker `er` (posted after soft-share) before edits.
  // Arm before take-frame so the `er` handler wrap is live when soft-share finishes.
  if (!doc._ro && !doc._eArmed) {
    doc._eArmed = 1;
    doc._eP = new Promise((r) => {
      doc._eR = r;
    });
  }
  doc._events.flushNow();
  const layoutReads = await doc._flushPendingLayout();
  const frame = await doc._request("frame", () => {
    doc._worker.postMessage({ type: "take-frame" });
  });
  const {
    commands,
    measureReqs,
    measureCount,
    outlineReqs,
    outlineCount,
    layoutReqs,
    layoutCount,
    strings,
  } = frame;
  doc._strings = strings || doc._strings;
    if (frame.position) { doc._position = frame.position; doc._positionReady = frame.positionReady; }
  doc._measureCount = measureCount | 0;
  doc._outlineCount = outlineCount | 0;
  doc._t = frame.t !== false;
  const drawCtx =
    doc._canvas && doc._canvas.getContext ? doc._canvas.getContext("2d") : null;
  const resolve = (id) => (strings && strings[id]) || "";
  if (doc._chromeEl && (frame.h || frame.hf)) {
    applyChromePatch(doc._chromeEl, { h: frame.h, hf: frame.hf, answerOrder: frame.answerOrder });
  } else if (frame.h && doc.onChrome) doc.onChrome(frame.h);
  // An empty frame means "layout not ready yet" (e.g. right after an edit reopens the view), so keep
  // the last good frame instead of clearing the page; the re-tick below paints the real one.
  const keep = commands.byteLength === 0 && doc._root && doc._root.firstChild;
  const result = keep ? { ops: 0 } : applyCommandBuffer(commands, {
    canvas: drawCtx,
    root: doc._root,
    resolve,
    images: doc._images,
    nodes: doc._nodes,
    append: frame.a,
    onError: doc.onAssetError,
  });
  tickPainted(doc);
  // An overlay-only frame leaves the grid nodes alone: tell what watches them for a new frame.
  if (result.part) doc._root.dispatchEvent(new Event("nx-frame"));
  if (frame.m && !doc._mq) {
    doc._mq = 1;
    requestAnimationFrame(() => { doc._mq = 0; tickReported(doc); });
  }
  if (typeof doc._hlPaint === "function") doc._hlPaint();
  doc._queueLayout(layoutReqs, layoutCount || 0, frame.layoutGen);
  // #737: first frame with grid content applied; parse-complete follows on `er`.
  if (!doc._fp && result.ops > 0 && doc._root) {
    doc._fp = 1;
    doc._root.dispatchEvent(
      new CustomEvent("nitro-first-paint", { bubbles: true, composed: true }),
    );
  }
  // Refine measures/outlines after apply without blocking first-paint: waitFirstPaint
  // only observes DOM between ticks, so awaiting measure-acked here kept ~0.6s on
  // cells_1m even after apply-before-measure. Fire-and-forget + bounded re-tick.
  const needRefine = (measureCount > 0 && measureReqs) || (outlineCount > 0 && outlineReqs);
  if (needRefine) {
    doc._refining = (async () => {
      try {
        if (measureCount > 0 && measureReqs) {
          const ctx = doc._measureCtx();
          const widths = fillMeasureWidths(
            ctx,
            measureCount,
            (i) => (strings && strings[measureReqs.fonts[i]]) || "sans-serif",
            (i) => measureReqs.sizes[i],
            (i) => (strings && strings[measureReqs.texts[i]]) || "",
          );
          await doc._request("measure-acked", () => {
            doc._worker.postMessage({ type: "measure-results", widths, gen: frame.measureGen }, [
              widths.buffer,
            ]);
          });
        }
        if (outlineCount > 0 && outlineReqs) {
          const { answerWorkerOutlines } = await import("./glyph-outline.js");
          await answerWorkerOutlines(
            doc._measureCtx(),
            outlineReqs,
            outlineCount,
            strings,
            (n, packed) =>
              doc._request("outline-acked", () => {
                doc._worker.postMessage(
                  { type: "outline-results", count: n, packed, gen: frame.outlineGen },
                  [packed.buffer],
                );
              }),
          );
        }
        doc._rt = (doc._rt | 0) + 1;
        if (doc._rt > 0 && doc._rt <= 6) tickReported(doc);
      } catch (e) {
        reportTick(doc, e);
      }
    })();
  } else {
    doc._rt = 0;
  }
  return {
    ...result,
    measured: measureCount || 0,
    outlined: outlineCount || 0,
    layoutReads,
  };
}
