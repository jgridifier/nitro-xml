// SPDX-License-Identifier: MIT
/**
 * applyEdit coalesce (microtask) + mut-frame edit+paint (one worker RT).
 * Installed from worker-host-tick on first tick (lazy — off eager brotli budget).
 *
 * applyEdit mut-frame is on for every format (incl. xlsx): Rust defers paint in
 * applyEdit, mut-frame's prepareFrame paints once, tick skips via `_nxPainted`.
 * For spreadsheets `_nxPainted` stays set across empty host rAF ticks (until
 * pending scroll/resize/pointer events) so a second prepareFrame cannot rebuild
 * CellIndex over cells_1m. Concurrent ticks await the in-flight edit flush.
 * shellAction / editorKey stay docx/pptx-only — xlsx bold on cells_1m still
 * regresses under mut-frame (#341 / re-check after #344/#345).
 */

import { extensionOf } from "../formats.js";
import { layoutMethods } from "./wd-layout.js";

function isSpreadsheet(doc) {
  const ext = extensionOf(doc && doc._name);
  return ext === "xlsx" || ext === "xlsm" || ext === "xltx" || ext === "xltm";
}

/**
 * Worker mutations since the last mut-frame paint: coalescer batches flushed to
 * the worker plus direct editorKey / shellAction calls (xlsx keeps those off
 * mut-frame). Pushed-but-unflushed events are not counted: the worker has not
 * seen them, so they cannot be in the painted frame (#679 — the old tick
 * short-circuit only looked at the pending queue, which the coalescer's rAF
 * had already drained before the element's tick rAF ran, so a click/typing
 * after a paste never took a fresh frame).
 */
function mutGen(doc) {
  const f =
    doc._events && typeof doc._events.f === "number" ? doc._events.f : 0;
  return (doc._nxMutGen | 0) + f;
}

const HINT = "Still loading — read-only until the workbook finishes parsing.";

function showHint(doc) {
  const root = doc._root && doc._root.getRootNode && doc._root.getRootNode();
  if (!root || !root.querySelector || root.querySelector('[data-testid="readonly-hint"]')) return;
  const el = (root.ownerDocument || root).createElement("div");
  el.setAttribute("data-testid", "readonly-hint");
  el.setAttribute("role", "status");
  el.style.cssText =
    "position:absolute;top:8px;left:50%;transform:translateX(-50%);z-index:9;padding:6px 12px;" +
    "border-radius:4px;background:#323130;color:#fff;font:13px system-ui,sans-serif;pointer-events:none";
  el.textContent = HINT;
  (doc._root.parentNode || doc._root).appendChild(el);
}

function hideHint(doc) {
  const root = doc._root && doc._root.getRootNode && doc._root.getRootNode();
  const el = root && root.querySelector && root.querySelector('[data-testid="readonly-hint"]');
  if (el) el.remove();
}

/**
 * The order the engine answered in. The worker answers requests one at a time, in the order they were asked, so a
 * message's arrival number is the order of the state it describes. Chrome (`h`) carries it as `answerOrder`, and
 * `applyChromePatch` drops a patch numbered below one it already applied: a frame is painted after an `await`, and a
 * newer `ui` read can apply its chrome first, which brought back a selection the click had already cleared (a stale
 * Table Layout tab). One counter for every document, so a new document's chrome never ranks below an old one's.
 */
let arrivals = 0;

/** An edit is waiting on edit-ready while the worker warms editing in slices: ask it to finish now. */
function editNow(doc) {
  if (!doc._eR || !doc._editWarming || doc._editWarmNudged || !doc._worker) return;
  doc._editWarmNudged = 1;
  doc._worker.postMessage({ type: "edit-now" });
}

export function patch(WorkerDocument) {
  if (WorkerDocument._nxPark) return;
  WorkerDocument._nxPark = 1;
  Object.assign(WorkerDocument.prototype, layoutMethods);
  WorkerDocument.prototype.whenEditReady = function () {
    editNow(this);
    return this._eP || Promise.resolve();
  };
  // Eager-free edit-ready: arm on first tick (lazy), resolve on worker `er`
  // after soft-share. Installed before take-frame so `er` cannot race the wrap.
  const origOnMessage = WorkerDocument.prototype._onMessage;
  WorkerDocument.prototype._onMessage = function (msg) {
    if (msg && typeof msg === "object") msg.answerOrder = ++arrivals;
    if (msg && msg.type === "calc") {
      // A commit is waiting on the calculation engine: "Calculating (n%)" in the status bar.
      // The status bar is in the ribbon around the viewer element, not inside the element's own shadow root.
      const viewer = this._root && this._root.getRootNode && this._root.getRootNode().host;
      const span = viewer && viewer.getRootNode().querySelector("[data-calc]");
      if (span) {
        span.hidden = msg.p < 0;
        span.textContent = msg.p < 0 ? "" : `Calculating (${msg.p}%)`;
      }
      // Edits taken during the build were just calculated: paint the values that depend on them.
      // The grid an edit painted is older than those values, so the tick must not keep it.
      if (msg.r) {
        this._nxPainted = 0;
        void this.tick().catch((error) => this.onError?.(error));
      }
      return;
    }
    if (msg && msg.type === "ew") {
      // The worker is turning editing on in slices (#1399); `edit-now` asks it to finish at once.
      this._editWarming = 1;
      return;
    }
    if (msg && msg.type === "er") {
      this._editWarming = 0;
      this._editWarmNudged = 0;
      if (this._eR) {
        this._eR();
        this._eR = null;
        hideHint(this);
        if (this._root)
          this._root.dispatchEvent(
            new CustomEvent("nitro-parse-complete", { bubbles: true, composed: true }),
          );
      }
      return;
    }
    // Frames carry the strings the host has not seen (from `sb`): merge them into the table it keeps.
    if (msg && msg.sb !== undefined && msg.strings) {
      const all = msg.sb ? this._strTable || (this._strTable = []) : (this._strTable = []);
      for (let i = 0; i < msg.strings.length; i++) all[msg.sb + i] = msg.strings[i];
      msg.strings = all;
    }
    return origOnMessage.call(this, msg);
  };

  const origEdit = WorkerDocument.prototype.applyEdit;
  const origTick = WorkerDocument.prototype.tick;
  const origKey = WorkerDocument.prototype.editorKey;
  const origSa = WorkerDocument.prototype.shellAction;

  // One frame request in flight at a time (mut-frame and the tick's take-frame). The worker builds each frame
  // after an await, so overlapping requests (a caret shell action, a key, a tick) could finish out of order
  // and the older frame, which predates a click, would paint last and bring back a selection the click had
  // cleared.
  async function frameLock(doc, fn) {
    const prev = doc._nxMf || Promise.resolve();
    let release;
    doc._nxMf = new Promise((r) => {
      release = r;
    });
    await prev;
    try {
      return await fn();
    } finally {
      release();
    }
  }

  async function mutFrame(doc, fields) {
    editNow(doc);
    if (doc._eR) await doc._eP;
    return frameLock(doc, async () => {
      // Snapshot the mutation generation the worker is about to paint: anything
      // that reaches the worker after this point is not in the frame.
      doc._nxMutBase = mutGen(doc);
      const msg = await doc._request("mut-frame", () => {
        doc._worker.postMessage({ type: "mut-frame", ...fields });
      });
      // Detach chrome JSON before retaining the frame for paint — otherwise the
      // large applyEdit payload overlaps commands/strings and inflates JS peak
      // (xlsx M was ~+1–2 MiB vs main).
      const result = msg.result;
      msg.result = null;
      doc._xf = msg;
      return result;
    });
  }

  async function flushEditQueue(doc) {
    editNow(doc);
    if (doc._eR) await doc._eP;
    // Host rAF ticks (element._tick) often overlap mut-frame. Waiting here stops
    // a concurrent take-frame/prepareFrame that rebuilds CellIndex over cells_1m.
    // An edit that arrives while a flush is in flight is flushed after it, not dropped: the flush already took its
    // queue, so leaving this one in `_eq` with `_er` set would strand it and every later edit (they only queue).
    while (doc._ef) await doc._efDone;
    doc._er = 0;
    const q = doc._eq;
    if (!q || !q.length) return;
    doc._eq = [];
    doc._ef = 1;
    let releaseFlush;
    doc._efDone = new Promise((r) => {
      releaseFlush = r;
    });
    try {
      if (doc._ej) {
        try {
          await doc._ej();
        } catch (err) {
          // The journal's original bytes could not be read: refuse these edits, never leave them waiting.
          for (const e of q) e.reject(err);
          return;
        }
      }
      const last = q[q.length - 1];
      for (let i = 0; i < q.length - 1; i++) {
        const e = q[i];
        try {
          e.resolve(await origEdit.call(doc, e.spec));
        } catch (err) {
          e.reject(err);
        }
      }
      try {
        // All formats: coalesce + mut-frame on the last edit (xlsx paint deferred in Rust).
        if (doc._worker && typeof doc._request === "function") {
          const result = await mutFrame(doc, { op: "a", spec: last.spec });
          if (doc._journal && !doc._replayingJournal && last.spec) {
            doc._journal.append({ spec: String(last.spec) });
          }
          const frame = doc._xf;
          doc._xf = null;
          if (frame && frame.commands) {
            const { paintFrame } = await import("./paint-frame.js");
            await paintFrame(doc, frame);
            notePainted(doc, frame);
          }
          last.resolve(result);
        } else {
          last.resolve(await origEdit.call(doc, last.spec));
        }
      } catch (err) {
        last.reject(err);
      }
    } finally {
      doc._ef = 0;
      const done = releaseFlush;
      doc._efDone = null;
      if (done) done();
    }
  }

  WorkerDocument.prototype.applyEdit = function (spec) {
    const s = spec || "";
    editNow(this);
    if (this._eR) {
      // #737: parse still running — refuse (never drop) and tell the user why.
      showHint(this);
      return Promise.reject(
        Object.assign(new Error("The workbook is still loading; editing unlocks when parsing finishes."), {
          name: "NitroError",
          code: "edit_not_ready",
        }),
      );
    }
    return new Promise((resolve, reject) => {
      if (!this._eq) this._eq = [];
      let key = null;
      try {
        const o = JSON.parse(s);
        if (o && o.command === "setCellInput")
          key = `c:${o.sheet | 0}:${o.row | 0}:${o.col | 0}`;
      } catch {
        /* raw */
      }
      const item = { spec: s, key, resolve, reject };
      if (key) {
        const i = this._eq.findIndex((e) => e.key === key);
        if (i >= 0) {
          const prev = this._eq[i];
          item.resolve = (r) => {
            prev.resolve(r);
            resolve(r);
          };
          item.reject = (e) => {
            prev.reject(e);
            reject(e);
          };
          this._eq[i] = item;
        } else this._eq.push(item);
      } else this._eq.push(item);
      if (this._er) return;
      this._er = 1;
      const run = () => {
        if (!this._er) return;
        void flushEditQueue(this);
      };
      if (typeof queueMicrotask === "function") queueMicrotask(run);
      else Promise.resolve().then(run);
    });
  };

  async function mutFrameAndPaint(doc, fields) {
    const result = await mutFrame(doc, fields);
    const frame = doc._xf;
    doc._xf = null;
    const answerOrder = frame && frame.answerOrder;
    if (frame && frame.commands) {
      const { paintFrame } = await import("./paint-frame.js");
      await paintFrame(doc, frame);
      notePainted(doc, frame);
    }
    return { result, answerOrder };
  }

  /** A worker's JSON answer as an object, numbered (see `arrivals`) so its chrome ranks against the frames'. */
  function numbered(json, answerOrder) {
    const r = JSON.parse(json);
    if (r && typeof r === "object" && answerOrder != null) r.answerOrder = answerOrder;
    return r;
  }

  /** A shell action with no frame (`ui`, zoom): the engine's answer, numbered. Same request as the document's own. */
  async function readNumbered(doc, op, arg) {
    if (!(doc._worker && typeof doc._request === "function")) return origSa.call(doc, op, arg);
    const msg = await doc._request("sa", () => doc._worker.postMessage({ type: "sa", op, arg: arg || "" }));
    try {
      return numbered(msg.result, msg.answerOrder);
    } catch {
      return { ui: null };
    }
  }

  // A mut-frame with an empty buffer, or one that still owes measure, outline, or
  // layout, is not the painted page. A later key can report measureCount 0 while the
  // previous batch is still awaiting, and its rAF tick can run before this flag is
  // set — so schedule the follow-up here, not only from the caller's tick.
  // Spreadsheet applyEdit mut-frame already paints a complete grid; layout reads are
  // queued via _queueLayout. A follow-up tick here would force a second worker RT and
  // erase the edit→screen win (xlsx cell S ~6ms → ~15ms after #349).
  function notePainted(doc, frame) {
    const bytes = frame.commands ? frame.commands.byteLength : 0;
    doc._nxPainted = 1;
    doc._nxPaintedGen = doc._nxMutBase ?? mutGen(doc);
    if (isSpreadsheet(doc)) return;
    if (
      bytes === 0 ||
      (frame.measureCount | 0) > 0 ||
      (frame.outlineCount | 0) > 0 ||
      (frame.layoutCount | 0) > 0
    ) {
      doc._nxFollow = 1;
      if (!doc._nxPoke) {
        doc._nxPoke = 1;
        const run = () => {
          doc._nxPoke = 0;
          if (!doc._nxFollow) return;
          void doc.tick().catch((error) => doc.onError?.(error));
        };
        if (typeof queueMicrotask === "function") queueMicrotask(run);
        else Promise.resolve().then(run);
      }
    }
  }

  WorkerDocument.prototype.editorKey = async function (ev, mac) {
    // Direct worker mutation (xlsx keeps editorKey off mut-frame): the next
    // tick must take a fresh frame, not short-circuit on the painted grid.
    this._nxMutGen = (this._nxMutGen | 0) + 1;
    if (isSpreadsheet(this) || !(this._worker && typeof this._request === "function")) {
      return origKey.call(this, ev, mac);
    }
    // Same ordering as worker-host editorKey (theme 8 / S3-1).
    if (this._events && typeof this._events.flushNow === "function") this._events.flushNow();
    const { result, answerOrder } = await mutFrameAndPaint(this, {
      op: "k",
      key: (ev && ev.key) || "",
      ctrl: !!(ev && ev.ctrlKey),
      meta: !!(ev && ev.metaKey),
      alt: !!(ev && ev.altKey),
      shift: !!(ev && ev.shiftKey),
      mac: !!mac,
    });
    try {
      return numbered(result || "{}", answerOrder);
    } catch {
      return {};
    }
  };

  WorkerDocument.prototype.shellAction = async function (op, arg = "") {
    // `ui` is a pure read: it must not defeat the _nxPainted short-circuit.
    if (op === "ui") return readNumbered(this, op, arg);
    // Direct worker mutation (xlsx keeps shellAction off mut-frame, and zoom
    // changes the painted view): the next tick must take a fresh frame.
    this._nxMutGen = (this._nxMutGen | 0) + 1;
    // Open-path zoom must stay cheap (no forced frame) on docx/pptx.
    if (op === "zoom-set" && !isSpreadsheet(this)) return readNumbered(this, op, arg);
    if (
      isSpreadsheet(this) ||
      !(this._worker && typeof this._request === "function")
    ) {
      // Pointer events batch until the next animation frame; a command posted ahead of them reads the
      // engine selection before the last click or drag lands (Insert Chart took A1:D5 for an A1:D6 drag).
      if (this._events && typeof this._events.flushNow === "function") this._events.flushNow();
      const r = await origSa.call(this, op, arg);
      // Ribbon / formula commands rewrite cells or grid state behind the sticky `_nxPainted` grid
      // (set by an earlier applyEdit mut-frame); without this the next tick short-circuits.
      if (op === "cmd" || op === "formula-commit" || op === "formula-cancel") this._nxPainted = 0;
      return r;
    }
    // Pointer / key events batch until the next animation frame; a command sent ahead of them (Ctrl+A right
    // after a click on the slide) would run first and the stale click would then undo it. Same as editorKey.
    if (this._events && typeof this._events.flushNow === "function") this._events.flushNow();
    const { result, answerOrder } = await mutFrameAndPaint(this, {
      op: "s",
      sa: op || "ui",
      arg: arg || "",
    });
    try {
      return numbered(result, answerOrder);
    } catch {
      return { ui: null };
    }
  };

  WorkerDocument.prototype.tick = async function (...args) {
    await flushEditQueue(this);
    const frame = this._xf;
    this._xf = null;
    if (frame && frame.commands) {
      const { paintFrame } = await import("./paint-frame.js");
      return paintFrame(this, frame);
    }
    if (this._nxPainted) {
      const follow = this._nxFollow;
      // Spreadsheet mut-frame already painted a complete grid. Clearing the flag on
      // the first short-circuit let host rAF ticks steal it before the caller's
      // await tick(), forcing prepareFrame + CellIndex::build over the full edit
      // grid (~150–250 ms → ~90 ms session-p50 outliers on cells_1m). Keep it until
      // the worker has seen a mutation the painted frame does not include: a
      // flushed event batch, an editorKey, or a mutating shellAction (#679).
      // The pending-queue check alone cannot see those — the coalescer's rAF
      // drains the queue before the element's tick rAF runs.
      const pending =
        this._events && typeof this._events.length === "number" ? this._events.length : 0;
      const settled = !follow && pending === 0 && mutGen(this) === (this._nxPaintedGen | 0);
      if (isSpreadsheet(this)) {
        if (settled) {
          return { ops: [], measured: 0, outlined: 0, layoutReads: 0 };
        }
        this._nxPainted = 0;
        this._nxFollow = 0;
        // Fall through: a mutation since the paint needs a fresh take-frame.
      } else {
        this._nxPainted = 0;
        this._nxFollow = 0;
        if (settled) return { ops: [], measured: 0, outlined: 0, layoutReads: 0 };
      }
    }
    const painted = await frameLock(this, () => origTick.apply(this, args));
    // editorKey places the caret before this tick, often against the pre-measure
    // frame. Re-place once the measured page is actually in the DOM.
    if (typeof this._nxReCaret === "function") this._nxReCaret();
    return painted;
  };
}
