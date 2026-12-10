// SPDX-License-Identifier: MIT
/**
 * Shared worker frame export (lazy — off eager brotli budget).
 * Used by take-frame and mut-frame (edit+paint in one round-trip).
 */

/**
 * Shrink mut-frame apply JSON so the host does not retain a second copy of the
 * chrome HTML alongside the command buffer (xlsx S heap regression). Keep the
 * short keys the element shell path needs: copy text (`c`; pptx shape copy `t`), hyperlink (`p`),
 * save / ribbon / key handled, the new comment's `id`, its caret `k` / selection start `a`, a Format Painter refusal (`pe`), Find & Replace's answer `fr`, a paste's count of removed control characters (`removedControlChars`), the word range `w` (double-click), and the pptx word-nav target `o`. Nested `ui` / `h` are dropped — chrome HTML is
 * delivered once via the frame's `h` field (see promote below).
 */
export function lightMutResult(result) {
  if (typeof result !== "string") return result;
  try {
    const o = JSON.parse(result || "{}");
    return JSON.stringify({
      save: !!o.save,
      ribbonAction: o.ribbonAction ?? null,
      handled: o.handled,
      k: o.k,
      a: o.a,
      id: o.id,
      fr: o.fr,
      w: o.w,
      o: o.o,
      c: o.c ?? o.copyText ?? null,
      t: o.t ?? null,
      p: o.p ?? o.pendingHyperlink ?? null,
      pe: o.pe ?? null,
      removedControlChars: o.removedControlChars,
    });
  } catch {
    return result;
  }
}

/** shellAction embeds chrome in result.h/hf without setting dirty_ui — lift into frame fields. */
export function chromeFromResult(result) {
  if (typeof result !== "string") return null;
  try {
    const o = JSON.parse(result || "{}");
    const out = {};
    if (typeof o.h === "string" && o.h) out.h = o.h;
    if (typeof o.hf === "string" && o.hf) out.hf = o.hf;
    return out.h || out.hf ? out : null;
  } catch {
    return null;
  }
}

/**
 * xlsx: the check for NOW / TODAY, one worksheet part per turn so paint and scroll messages run between steps.
 * The host sends `settle-clock` once it has reported `nitro-load`, so neither the first paint nor the load
 * handshake waits for it (the worker is busy while it runs). The grid shows the cached values until then; when
 * the workbook reads the clock its formulas then hold today's values, and the host repaints (the `calc`
 * message with `r`, as after a calculation that finished).
 */
export async function settleClock(handle, workerSelf) {
  if (typeof handle.settleClock !== "function" || handle.documentFormat?.() !== "xlsx") return;
  const turn = () => new Promise((resolve) => setTimeout(resolve, 0));
  try {
    let step;
    do {
      await turn();
      // The document was replaced or disposed while this waited: nothing is left to settle.
      if (!handle.__wbg_ptr) return;
      step = handle.settleClock();
    } while (step >= 0);
    if (step === -2) workerSelf.postMessage({ type: "calc", p: -1, r: 1 });
  } catch (err) {
    console.error("nitro-xml: checking the workbook for NOW and TODAY failed", err);
  }
}

export async function buildAndPostFrame(handle, workerSelf, extra = {}) {
  const pendingChrome = workerSelf._pendingEditorChrome === 1;
  const erOwed = workerSelf._erOwed === 1;
  if (handle.t !== false || workerSelf._openFrameApplied) handle.prepareFrame();
  else workerSelf._openFrameApplied = true;
  const commits = handle.takeGeometryCommits?.() || [];
  // Send commits before any later paint failure so recovery retains successful edits.
  if (commits.length) workerSelf.postMessage({ type: "geometry-commits", commits });
  const geometryError = handle.takeGeometryError?.();
  if (geometryError) throw geometryError;
  let chromeHtml =
    typeof handle.takeChromeIfDirty === "function"
      ? handle.takeChromeIfDirty() || null
      : null;
  let chromeFormula =
    typeof handle.takeFormulaChromeIfDirty === "function"
      ? handle.takeFormulaChromeIfDirty() || null
      : null;
  if (!chromeHtml && !chromeFormula && (extra.type || "frame") === "mut-frame") {
    const lifted = chromeFromResult(extra.result);
    if (lifted) {
      chromeHtml = lifted.h || null;
      chromeFormula = lifted.hf || null;
    }
  }
  // xlsx mut-frame already paints a complete sticky grid (`_nxPainted`); the host
  // never re-ticks to apply CanvasTextMeasure results, so posting measures here
  // only adds a dead worker round-trip on every novel cell string. Drop pending
  // so the queue does not grow; a later take-frame can re-request on scroll/resize.
  let measureReqs = null;
  let measureGen = 0;
  let measureCount = 0;
  const frameType = extra.type || "frame";
  const skipXlsxMutMeasures =
    frameType === "mut-frame" &&
    typeof handle.documentFormat === "function" &&
    handle.documentFormat() === "xlsx";
  if ((handle.measureCount | 0) > 0) {
    const t = handle.takeMeasureReqs();
    measureGen = t[3];
    if (!skipXlsxMutMeasures) {
      measureReqs = { fonts: t[0], sizes: t[1], texts: t[2] };
      measureCount = measureReqs.fonts.length;
    }
  }
  let outlineReqs = null,
    outlineCount = 0,
    outlineMod = null;
  if ((handle.outlineCount | 0) > 0) {
    outlineMod = await import("./outline-worker.js");
    ({ outlineReqs, outlineCount } = outlineMod.takeOutlineFrame(handle));
  }
  // The table only grows: the worker keeps what it has exported and asks for the new tail, so a frame costs the
  // strings it added, not every string the document ever interned.
  const known = workerSelf._strs || (workerSelf._strs = []);
  const exported = handle.exportStrings(known.length);
  for (let i = 0; i < exported.length; i++) known.push(exported[i]);
  // The host keeps the table too: a frame carries only the strings it has not been sent (from index `sb`), so a long
  // document's frame does not clone tens of thousands of strings that never changed.
  if (workerSelf._strsOf !== known) {
    workerSelf._strsOf = known;
    workerSelf._strsSent = 0;
  }
  let sent = workerSelf._strsSent;
  let layoutReqs = null;
  let layoutCount = 0;
  let layoutGen = 0;
  if ((handle.layoutCount | 0) > 0) {
    const taken = handle.takeLayoutReqs();
    layoutReqs = { nodes: taken[0], kinds: taken[1], props: taken[2] };
    layoutCount = layoutReqs.nodes.length;
    layoutGen = taken[3];
    for (let i = 0; i < layoutCount; i++) {
      const p = layoutReqs.props[i];
      if (p && known[p] === undefined) {
        known[p] = handle.resolve(p) || "";
        // A string the host would have to patch into what it already holds: send the table again.
        if (p < sent) sent = 0;
      }
    }
  }
  const strings = known.slice(sent);
  workerSelf._strsSent = known.length;
  const commands = handle.takeFrameCommands();
  const transfer = [commands.buffer];
  if (measureReqs) {
    transfer.push(
      measureReqs.fonts.buffer,
      measureReqs.sizes.buffer,
      measureReqs.texts.buffer,
    );
  }
  if (outlineReqs) outlineMod.transferOutlineBuffers(outlineReqs, transfer);
  if (layoutReqs) {
    transfer.push(
      layoutReqs.nodes.buffer,
      layoutReqs.kinds.buffer,
      layoutReqs.props.buffer,
    );
  }
  const type = frameType;
  const result =
    type === "mut-frame" ? lightMutResult(extra.result) : extra.result;
  const snapshot = JSON.parse(handle.shellAction?.("host-position", "") || "null");
  const positionReady = snapshot?._ready;
  if (snapshot) delete snapshot._ready;
  workerSelf.postMessage(
    {
      type,
      a: handle.frameAppend,
      position: snapshot, positionReady,
      result,
      h: chromeHtml,
      hf: chromeFormula,
      commands,
      measureReqs,
      measureCount,
      measureGen,
      outlineReqs,
      outlineCount,
      outlineGen: outlineReqs ? outlineReqs.gen : 0,
      layoutReqs,
      layoutCount,
      layoutGen,
      strings,
      sb: sent,
      t: handle.t !== false,
      m: handle.more,
    },
    transfer,
  );
  // Paint first so embed waitFirstPaint excludes soft-share; then unlock + signal
  // edit-ready so timed edits never race ensure_edit materialise.
  if (pendingChrome || erOwed) {
    workerSelf._pendingEditorChrome = 0;
    workerSelf._erOwed = 0;
    await new Promise((r) => setTimeout(r, 0));
    // When another op unlocked the chrome first the session already exists; `er` is still owed.
    if (pendingChrome) {
      handle.setReadOnly(false);
      handle.loadEditorChrome();
    }
    workerSelf.postMessage({ type: "er" });
    if (typeof handle.documentFormat === "function" && handle.documentFormat() === "xlsx") {
      (await import("./calc-warm.js")).startCalcWarm(handle, workerSelf);
    }
  }
}
