// SPDX-License-Identifier: MIT
/**
 * Text-input proxy (lazy; off the eager budget). A visually hidden <textarea> inside `.v` is the
 * real focus target of an editable viewer, so the browser's text-input stack reaches the editor:
 * IME composition, dead keys / AltGr, mobile virtual keyboards, dictation, and native
 * copy / cut / paste (including the context menu and the iOS/Android selection toolbar).
 *
 * Plain printable keys and Backspace/Delete/Enter still take the existing keydown -> `editorKey`
 * path (the proxy cancels their default so the textarea never sees them twice). Typed text keeps the
 * order the browser fired it in: the keydown path calls `editorKey` synchronously from the event, so every
 * key the proxy replays is also dispatched synchronously from its event (`sendKeys`), never one await at a
 * time, or a following ASCII keydown would overtake the characters still being replayed. Everything the
 * keydown path cannot express arrives here as `beforeinput` / `compositionend` / `paste` and is
 * replayed as `editorKey` calls through the same `document.editorKey` the keydown path uses (so
 * the docx caret wrapper sees it). The textarea is parked at the caret / active cell so the IME
 * candidate window opens next to the text being edited.
 */
import { applyChromePatch } from "./chrome-patch.js";
import { CLIP_OPTIONS, PASTE_MODES, TEXT_OPTIONS, needsFormulas, pasteBlock, specOf } from "./xlsx-paste-modes.js";

const STYLE =
  ".nxp{position:absolute;z-index:6;margin:0;padding:0;border:0;outline:0;resize:none;overflow:hidden;" +
  "width:2px;height:1.2em;opacity:0;background:transparent;color:transparent;caret-color:transparent;" +
  "font:16px/1.2 system-ui,sans-serif;white-space:pre;pointer-events:none;left:0;top:0}";

// Keys the keydown path owns; the proxy must not also turn their input events into edits.
const OWNED = { Backspace: 1, Delete: 1, Enter: 1 };
const CMD_KEY = (e) => (e.ctrlKey || e.metaKey) && !e.altKey;

/** Split pasted/committed text into editor keys: one per code point, line breaks become Enter. */
export function keysOf(text) {
  const out = [];
  for (const ch of String(text).replace(/\r\n?/g, "\n")) out.push(ch === "\n" ? "Enter" : ch);
  return out;
}

/** Parse clipboard text as a TSV block (Excel's text/plain flavour); trailing newline ignored. */
export function parseTsv(text) {
  const t = String(text).replace(/\r\n?/g, "\n").replace(/\n$/, "");
  return t.split("\n").map((r) => r.split("\t"));
}

/** A1 / A1:B2 -> { row, col } of the top-left cell (0-based). */
export function topLeft(ref) {
  const m = /^\$?([A-Za-z]{1,3})\$?(\d+)/.exec(ref || "");
  if (!m) return null;
  let col = 0;
  for (const c of m[1].toUpperCase()) col = col * 26 + c.charCodeAt(0) - 64;
  return { row: +m[2] - 1, col: col - 1 };
}

/** A1 / A1:B2 -> { r0, c0, r1, c1 } (0-based, normalised); null for whole-row/column or unparsable refs. */
export function rangeOf(ref) {
  const [a, b] = String(ref || "").split(":");
  const p = topLeft(a);
  const q = b === undefined ? p : topLeft(b);
  if (!p || !q) return null;
  return { r0: Math.min(p.row, q.row), c0: Math.min(p.col, q.col), r1: Math.max(p.row, q.row), c1: Math.max(p.col, q.col) };
}

export function attach(el) {
  if (el._nxp) return;
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v) return;
  el._nxp = 1;
  const listeners = new AbortController();
  const listen = (target, type, fn, opts = {}) => target.addEventListener(type, fn, { ...(typeof opts === 'boolean' ? {capture:opts} : opts), signal:listeners.signal });
  const originalAction = el.shellAction;

  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const ta = document.createElement("textarea");
  ta.className = "nxp";
  ta.setAttribute("part", "input");
  ta.setAttribute("aria-label", "Document text input");
  ta.setAttribute("autocomplete", "off");
  ta.setAttribute("autocorrect", "off");
  ta.setAttribute("autocapitalize", "off");
  ta.setAttribute("spellcheck", "false");
  ta.rows = 1;
  v.appendChild(ta);
  el._nxpTa = ta;

  const editable = () => el.readonly === false && el.document;
  const mac =
    typeof navigator !== "undefined" &&
    /mac|iphone|ipad|ipod/i.test((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "");
  let composing = false;
  let keyOwned = false; // the last keydown was a key the keydown path handles itself
  let cutKeyAt = 0;
  const report = (err) => (el._fail ? el._fail(err) : el._emitError(err));
  // Jobs that must wait before they can dispatch anything (clipboard reads, F2 after the selection sync): one at a time.
  let queue = Promise.resolve();
  let slowJobs = 0;
  let plainAt = -Infinity; // when Ctrl+Shift+V went down: Word's Keep Text Only
  // Everything dispatched so far (never rejects): a slow job starts only after those keys were answered.
  let sent = Promise.resolve();

  /** Where the text cursor is, in client px: docx caret bar, xlsx active cell, else top-left of the view. */
  const anchor = () => {
    const bar = sr.querySelector(".nxc");
    if (bar && bar.style.display === "block") return bar.getBoundingClientRect();
    const cell = sr.querySelector(".xg-active");
    if (cell) return cell.getBoundingClientRect();
    return v.getBoundingClientRect();
  };
  const park = () => {
    const a = anchor();
    const vr = v.getBoundingClientRect();
    ta.style.left = Math.max(0, Math.min(a.left - vr.left, vr.width - 4)) + "px";
    ta.style.top = Math.max(0, Math.min(a.top - vr.top, vr.height - 4)) + "px";
    ta.style.height = Math.max(16, a.height || 16) + "px";
  };

  /** One editor key, painted like the keydown path does (chrome refresh + frame). */
  const key = async (k, mods) => {
    const d = el.document;
    if (!d || !d.editorKey) return null;
    const r = await d.editorKey({ key: k, ...mods }, mac);
    if (r && r.handled && el._ch) applyChromePatch(el._ch, r);
    return r;
  };
  const enqueue = (fn) => {
    slowJobs++;
    queue = queue
      .then(async () => {
        await sent;
        return fn();
      })
      .catch(report)
      .then(() => {
        slowJobs--;
      });
    return queue;
  };
  /**
   * Dispatch editor keys in call order. All of them reach `editorKey` now, synchronously, exactly as a keydown does
   * (the engine and the caret wrappers keep call order); only when a slow job is still waiting do they queue behind it.
   */
  const sendKeys = (ks) => {
    const dispatch = () => {
      const p = Promise.all(ks.map((k) => key(k)))
        .then(() => el._tick())
        .catch(report);
      sent = Promise.all([sent, p]);
      return p;
    };
    return slowJobs ? enqueue(() => void dispatch()) : dispatch();
  };
  const typeText = (text) => sendKeys(keysOf(text));

  // ---- focus ----
  const focus = (touch) => {
    if (!editable()) return;
    ta.inputMode = touch && el.localName === "nitro-xlsx" ? "none" : "text";
    park();
    if (el.shadowRoot.activeElement !== ta) ta.focus({ preventScroll: true });
  };
  listen(v, "pointerdown", (e) => e.button === 0 && e.pointerType !== "touch" && focus(false));
  // Mobile keyboards only open from a gesture end (click), not from pointerdown.
  listen(v, "click", (e) => focus(e.pointerType === "touch"));
  listen(v, "focus", () => focus(false));
  // The proxy attaches lazily: a ribbon click that handed focus back to the viewer before then left it on `.v`,
  // which never sees Ctrl+S / clipboard keys; move it to the proxy now (#771).
  if (sr.activeElement === v) focus(false);

  // Excel: double-clicking a cell edits it in place with the caret after the existing text (the second
  // click only re-selects the cell, so it must not replace the content). Same path as F2.
  if (el.localName === "nitro-xlsx") {
    // Opt-in test trace (window.__nxTraceOn): which dblclick steps ran. A no-op otherwise.
    const tr = (k, d) => {
      if (window.__nxTraceOn) (window.__nxTrace ||= []).push({ k, t: Math.round(performance.now()), ...d });
    };
    const openAtPoint = (e) => {
      tr("loader.dblclick", { editable: editable(), button: e.button, detail: e.detail });
      if (!editable() || e.button !== 0) return;
      // A double-click on the fill handle fills down to the end of the data beside the selection; it does not edit.
      if (el._nxFill && el._nxFill.dblclick(e)) return;
      // Cells sit under the pointer-transparent grid layer, so hit-test by point (headers are not cells).
      const onCell = sr.elementsFromPoint(e.clientX, e.clientY).some((n) => n.classList.contains("xg-c") || n.classList.contains("xg-tx"));
      // F2 edits the engine's active cell, and the pointer selection reaches the engine asynchronously (and not at all
      // when the press found the editor still mounted): select the double-clicked cell explicitly, then F2, in that
      // order, or F2 can open the previously selected cell (an empty editor in WebKit).
      const plain = !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey;
      const inEditor = plain && sr.elementsFromPoint(e.clientX, e.clientY).some((n) => n.classList.contains("xg-edit"));
      tr("loader.dblclick.hit", { onCell, plain, inEditor });
      if (onCell) void enqueue(async () => {
        if (el._nxGridSel) {
          await el._nxGridSel.settled();
          tr("loader.settled", {});
          if (plain && !inEditor) tr("loader.selectCellAt", { ok: await el._nxGridSel.selectCellAt(e.clientX, e.clientY) });
        }
        // In a PivotTable, where typing is refused, it lists the rows behind the number (`xlsx-pivot.js`).
        el._nxDbl = plain;
        const r = await key("F2").finally(() => (el._nxDbl = false));
        tr("loader.F2", { handled: !!(r && r.handled), editorMounted: !!sr.querySelector(".xg-edit") });
        el._tick();
      });
    };
    // WebKit drops the second click and the dblclick when the pressed node (the cell's text span) is replaced by a
    // repaint between press and release (#918): the press (detail 2) and release still arrive. So the double-click is
    // taken from the second press and acted on at its release, after the selection sync the release queues; the
    // native dblclick that follows in Chromium and Firefox is then ignored (one open per gesture).
    let dblArm = null;
    let dblOpened = false;
    listen(v, "mousedown", (e) => {
      dblOpened = false;
      // The press already focused the proxy (pointerdown). Letting the default run moves focus to `.v` and the focus
      // listener moves it back: a blur/focus round trip per press (the double focus churn seen in WebKit traces).
      if (e.button === 0 && editable() && el.shadowRoot.activeElement === ta && !(e.target.closest && e.target.closest(".xg-edit,[data-nx-ui],input,textarea,select,button,[contenteditable]"))) e.preventDefault();
      dblArm = e.button === 0 && e.detail === 2 ? { button: e.button, detail: e.detail, clientX: e.clientX, clientY: e.clientY, shiftKey: e.shiftKey, ctrlKey: e.ctrlKey, metaKey: e.metaKey, altKey: e.altKey } : null;
    }, true);
    listen(v, "mouseup", (e) => {
      const a = dblArm;
      dblArm = null;
      // A press-drag-release is a selection, not a double-click.
      if (!a || e.button !== 0 || Math.abs(e.clientX - a.clientX) > 4 || Math.abs(e.clientY - a.clientY) > 4) return;
      dblOpened = true;
      openAtPoint(a);
    }, true);
    listen(v, "pointercancel", () => { dblArm = null; }, true);
    listen(v, "dblclick", (e) => {
      if (dblOpened) {
        dblOpened = false;
        tr("loader.dblclick.dup", {});
        return;
      }
      openAtPoint(e);
    });
  }

  // ---- keys: stop the textarea double-inserting what the keydown path already handles ----
  listen(ta, "keydown", (e) => {
    if (composing || e.isComposing || e.keyCode === 229) {
      keyOwned = false;
      return;
    }
    keyOwned = !!OWNED[e.key];
    // The shell resolves Ctrl+Z / Ctrl+Y asynchronously (matchShortcut), after the browser's default action has
    // already run. WebKit's default is a frame-wide native undo that replays text typed into a closed menu's
    // search box and moves focus into that hidden input (focus falls to <body>), so cancel it here, synchronously.
    // The engine still gets the key: preventDefault does not stop the shell's listener.
    if (el.localName === "nitro-xlsx" && CMD_KEY(e) && /^[zy]$/i.test(e.key)) e.preventDefault();
    // Hide / Unhide Rows and Columns (Ctrl+9, Ctrl+0 and with Shift), the border chords (Ctrl+Shift+&, Ctrl+Shift+_) and
    // Format Cells on the Font tab (Ctrl+Shift+F, Ctrl+Shift+P) and the formula bar toggle (Ctrl+Shift+U) are matched asynchronously like the keys above, so the
    // browser's own meaning (Ctrl+9 last tab, Ctrl+0 zoom reset, ...) is cancelled here. A key the browser keeps for
    // itself (Firefox's Ctrl+Shift+P private window) never reaches the page, and nothing can cancel that one.
    if (el.localName === "nitro-xlsx" && CMD_KEY(e) && (/^[90()&_]$/.test(e.key) || (e.shiftKey && /^[fpu]$/i.test(e.key)))) e.preventDefault();
    if (CMD_KEY(e) && (e.key === "x" || e.key === "X")) cutKeyAt = performance.now();
    if (CMD_KEY(e) && /^v$/i.test(e.key)) plainAt = e.shiftKey ? performance.now() : -Infinity;
    // A textarea with nothing selected may fire no copy / cut event, so the shape clipboard keys are taken here.
    if (CMD_KEY(e) && !e.shiftKey && /^[cx]$/i.test(e.key) && editable() && shapeSelected()) {
      e.preventDefault();
      void shapeCmd(e.key.toLowerCase() === "c" ? "home.copy" : "home.cut");
      return;
    }
    // Printable keys are inserted by the keydown -> editorKey path; cancel the native insert
    // synchronously (the async handler cannot). Dead keys have key "Dead" and keep composing.
    // Alt / AltGr / Option chords produce text the editor path ignores: leave those to beforeinput.
    const plain = !e.ctrlKey && !e.metaKey && !e.altKey;
    // Tab / Shift+Tab move the active cell (editorKey), so the browser must not also move focus
    // (WebKit dropped every later key once focus left the grid); the async editorKey reply is too late.
    // Word: Tab / Shift+Tab change a list item's level. The editor says asynchronously whether it took the
    // Tab (el._tabFree); a Tab it did not take is let through once, so the document is not a keyboard trap.
    const docxTab = e.key === "Tab" && !e.ctrlKey && !e.metaKey && !e.altKey && el.localName === "nitro-docx" && !el._tabFree;
    if (e.key !== "Tab") el._tabFree = false;
    if ((plain && [...e.key].length === 1) || keyOwned || (plain && e.key === "Tab" && el.localName === "nitro-xlsx") || docxTab) e.preventDefault();
  });

  // ---- beforeinput: soft keyboards, dictation, autocorrect, native edit commands ----
  listen(ta, "beforeinput", (e) => {
    const t = e.inputType;
    // Undo / redo belong to the engine (Ctrl+Z reaches it through the key path). WebKit's native undo is frame-wide:
    // it replays text typed earlier into any input on the page (a closed menu's search box) and moves the selection,
    // and so the focus, into that now-hidden input, which drops focus to <body> and kills every later shortcut.
    if (t === "historyUndo" || t === "historyRedo") {
      e.preventDefault();
      return;
    }
    if (!editable()) return;
    if (e.isComposing || composing) return; // composition is committed at compositionend
    if (t === "insertText" || t === "insertReplacementText" || t === "insertFromDrop") {
      e.preventDefault();
      if (e.data != null) void typeText(e.data);
    } else if (t === "insertLineBreak" || t === "insertParagraph") {
      e.preventDefault();
      if (!keyOwned) void typeText("\n");
    } else if (t === "deleteContentBackward" || t === "deleteContentForward") {
      e.preventDefault();
      if (!keyOwned) void sendKeys([t === "deleteContentBackward" ? "Backspace" : "Delete"]);
    } else if (t === "insertFromPaste" || t === "deleteByCut") {
      e.preventDefault(); // paste/cut events own these
    }
    keyOwned = false;
  });

  // ---- IME composition: the preedit is written into the document live (like Word) and replaced
  // by diff on every update, so Android keyboards (which compose every word) look immediate. ----
  let pre = ""; // preedit text currently in the document
  const replacePre = (next) => {
    const a = Array.from(pre);
    const b = Array.from(next);
    let n = 0;
    while (n < a.length && n < b.length && a[n] === b[n]) n++;
    pre = next; // the document holds `next` once these keys land; the next update diffs against it at once
    return sendKeys([...a.slice(n).map(() => "Backspace"), ...keysOf(b.slice(n).join(""))]);
  };
  listen(ta, "compositionstart", () => {
    composing = true;
    pre = "";
    park();
  });
  listen(ta, "compositionupdate", (e) => {
    if (!editable()) return;
    park();
    void replacePre(e.data || "");
  });
  listen(ta, "compositionend", (e) => {
    composing = false;
    ta.value = "";
    if (editable()) {
      void replacePre(e.data || "");
      pre = "";
    }
  });

  // ---- clipboard ----
  let lastCopy = ""; // fallback for ribbon Paste when the browser denies clipboard reads
  // xlsx: input texts (formulas included) of the last in-app copy, so pasting it back keeps formulas.
  let lastCells = null;
  el._nxpHoldsCells = () => !!lastCells;
  // Copy Formatting (Format Painter) was used after the last copy: Ctrl+Shift+V paints that, not the copied cells' formats.
  let painterNewer = false;
  /** Remember what a copy put on the clipboard (Ctrl+C via the shortcut table, copy event, ribbon, menu). */
  const rememberCopy = (r) => {
    if (r && r.c != null) lastCopy = r.c;
    lastCells = (r && r.cells) || null;
    painterNewer = false;
    dropPaste(); // a new copy ends the Paste Options of the paste before it
    dropCut(false); // a new copy ends a pending cut (cutCells marks its own after copying)
    dropCopy();
    if (isXlsx && r && r.c != null && !editingCell()) void markCopy(); // an empty cell too
    return r;
  };
  const copyOut = async () => {
    el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
    return el.shellAction("copy");
  };
  const isXlsx = el.localName === "nitro-xlsx";
  const editingCell = () => !!sr.querySelector(".xfb-editing");
  /** Active sheet index and selection range of the workbook, from the shell UI snapshot. */
  const sel = async () => {
    // A click/drag just before Ctrl+V or Cut is still queued in the loader until the next frame.
    el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
    const ui = (await el.shellAction("ui")).ui || {};
    const tab = (ui.tabs || []).find((t) => t.active);
    return { rg: rangeOf(ui.selection), sheet: tab ? tab.index : 0 };
  };
  /** The chrome patch an engine command answered with, applied the way a handled key's is (undo state, formula bar). */
  const adoptPatch = (last) => {
    let patch = null;
    try {
      patch = last && JSON.parse(last);
    } catch {
      /* chrome payload is optional */
    }
    if (patch && el._ch) applyChromePatch(el._ch, patch);
    el._tick();
  };
  /** One undoable setCellBlock for a grid of cell input texts. True when written; false when refused (and said so). */
  const writeBlock = async (sheet, row, col, rows, from, withNotes) => {
    const d = el.document;
    if (!d || !d.applyEdit) return false;
    let last;
    try {
      // A plain paste of a copy brings the copied cells' notes; the paste options (Values, Formulas, ...) do not.
      const fromSheet = withNotes && from ? from.sheet : undefined;
      last = await d.applyEdit(JSON.stringify({ command: "setCellBlock", sheet, row, col, rows, fromRow: from && from.row, fromCol: from && from.col, fromSheet }));
    } catch (e) {
      // Paste or Cut into a PivotTable or a protected sheet: nothing changed; say why in Excel's words.
      if (!(e && (e.code === "pivot_cell_read_only" || e.code === "sheet_protected"))) throw e;
      await (await import("./xlsx-pivot.js")).showPivotRefusal(el, e);
      return false;
    }
    adoptPatch(last);
    return true;
  };
  /** A refusal of a paste or a move: nothing changed; the engine's own message says why (a box, and the `error` event). */
  const refused = async (e, title) => {
    if (e && (e.code === "pivot_cell_read_only" || e.code === "sheet_protected")) return void (await (await import("./xlsx-pivot.js")).showPivotRefusal(el, e));
    const { showRefusal } = await import("./xlsx-clip-ui.js");
    const message = String((e && e.message) || e).replace(/^rolled back `[^`]+`: /, "");
    await showRefusal(el, Object.assign(new Error(message), { code: e && e.code }), title);
  };
  /** Whether the copy carries the in-workbook snapshot (formats, merges, validations) that `pasteCells` writes. */
  const hasClip = (cells) => !!cells && Array.isArray(cells.styles);
  /**
   * One undoable `pasteCells`: the in-workbook copy `clip` written at `row`, `col` as `spec` says (its mode, operation,
   * skip blanks, transpose: xlsx-paste-modes.js). `fill` is the selection's size: the engine fills it with copies of the block when it is a whole multiple of it (Excel's tiling).
   */
  const pasteClip = async (clip, spec, sheet, row, col, fill) => {
    const d = el.document;
    if (!d || !d.applyEdit) return false;
    let last;
    try {
      last = await d.applyEdit(JSON.stringify({ command: "pasteCells", sheet, row, col, ...spec, clip, fill }));
    } catch (e) {
      // A refused paste changed nothing; any failure of this command is the engine's answer, never swallowed.
      await refused(e, "Paste");
      return false;
    }
    adoptPatch(last);
    return true;
  };
  /** The cells a Cut marked (sheet, range and the clipboard text it put out), moved by the next Paste of that text. */
  let pendingCut = null;
  // The clipboard text of a cut that was cancelled (Escape, an edit): Excel's Paste is unavailable for it, so pasting it does nothing.
  let cancelledCut = null;
  const touchCut = () => void checkCut();
  /**
   * The cells the last Copy took: moving dashes stand round them, as in Excel, and Enter pastes them, until an edit that is
   * not a paste of them, a key that starts one, or Escape. `ep` is where the undo history was at the copy or its last paste.
   */
  let copied = null;
  const touchCopy = () => void checkCopy();
  const repaintSel = () => el._nxGridSel && el._nxGridSel.repaint && el._nxGridSel.repaint();
  const dropCopy = () => {
    if (!copied) return;
    if (el._d && el._d._mutationTouches) el._d._mutationTouches.delete(touchCopy);
    copied = null;
    el._nxCopied = null;
    repaintSel();
  };
  const markCopy = async () => {
    const text = lastCopy;
    // The cells the copy itself named: the selection may have moved on since. (A very large copy names none.)
    const c = lastCells;
    const at = c && c.rows && c.rows.length ? { sheet: c.sheet, rg: { r0: c.row, c0: c.col, r1: c.row + c.rows.length - 1, c1: c.col + Math.max(1, c.rows[0].length) - 1 } } : null;
    try {
      const [{ rg, sheet }, ep] = await Promise.all([at || sel(), editPos()]);
      // A newer copy, a cut of these cells or an edit came in between: nothing to mark.
      if (!rg || text !== lastCopy || pendingCut || editingCell()) return;
      copied = { text, ep };
      el._nxCopied = { sheet, rg };
      repaintSel();
      if (el._d && el._d._mutationTouches) el._d._mutationTouches.add(touchCopy);
    } catch (e) {
      el._emitError(e);
    }
  };
  /** Any edit since the copy that was not a paste of it ends the marks. */
  const checkCopy = async () => {
    const c = copied;
    if (!c || c.pasting) return;
    try {
      const ep = await editPos();
      if (copied === c && !c.pasting && ep !== null && ep !== c.ep) dropCopy();
    } catch (e) {
      el._emitError(e);
    }
  };
  /** Ends the pending cut: the outline goes; `cancelled` also makes a paste of its text a no-op. */
  const dropCut = (cancelled) => {
    if (cancelled && pendingCut) cancelledCut = pendingCut.text;
    else if (!cancelled) cancelledCut = null;
    if (el._d && el._d._mutationTouches) el._d._mutationTouches.delete(touchCut);
    if (!pendingCut) return;
    pendingCut = null;
    el._nxCut = null;
    el._nxGridSel && el._nxGridSel.repaint && el._nxGridSel.repaint();
  };
  /** Where the undo history is (the engine's `editPosition`), as the unsaved-changes tracker reads it. */
  const editPos = async () => {
    const d = el._d;
    if (!d || !d._worker || !d._request) return null;
    const msg = await d._request("edit-pos", () => d._worker.postMessage({ type: "edit-pos" }));
    if (!msg || typeof msg.ep !== "number") throw new Error("cut: the worker sent no edit position");
    return msg.ep;
  };
  /** Any edit made since the cut (typing, Delete, any engine edit) cancels it, as in Excel. */
  const checkCut = async () => {
    const cut = pendingCut;
    if (!cut) return;
    try {
      const ep = await editPos();
      if (pendingCut === cut && ep !== null && ep !== cut.ep) dropCut(true);
    } catch (e) {
      el._emitError(e);
    }
  };
  // Keys that leave the marks of a Copy or Cut alone: moving, selecting, copying again, pasting, and the ribbon's Alt.
  const KEEPS_MARKS = /^(Arrow|Page|Home$|End$|Tab$|Shift$|Control$|Alt|Meta$|CapsLock$|F6$|F10$|ContextMenu$)/;
  listen(sr, "keydown", (e) => {
    if ((!pendingCut && !copied) || editingCell() || e.isComposing) return;
    if (e.key === "Escape") {
      dropCut(true);
      return dropCopy();
    }
    if (e.target !== ta) return;
    // Enter pastes what the dashes stand round, once, and takes them away (Excel's "press ENTER to paste").
    if (e.key === "Enter" && !CMD_KEY(e) && !e.altKey && !e.shiftKey) {
      e.preventDefault();
      e.stopImmediatePropagation();
      return void pasteText(lastCopy).then(dropCopy, report);
    }
    if (e.altKey || KEEPS_MARKS.test(e.key) || (CMD_KEY(e) && /^[cvxa ]$/i.test(e.key))) return;
    // A key that types or edits ends them at once: waiting for the engine's answer would let a quick Enter paste over it.
    if (CMD_KEY(e) || [...e.key].length === 1 || /^(F2|Delete|Backspace)$/.test(e.key)) {
      if (!CMD_KEY(e)) dropCut(true);
      dropCopy();
    }
  }, true);
  listen(ta, "compositionstart", () => (dropCut(true), dropCopy()));
  listen(sr, "dblclick", () => (dropCut(true), dropCopy()));
  const colName = (c) => {
    let s = "";
    for (let n = c + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
    return s;
  };
  const a1 = (r, c) => colName(c) + (r + 1);
  /** The engine's `moveCells` (one undo step): `rg` of `sheet` lands with its top-left cell on `row`, `col` of `toSheet`. True when moved; a refusal changed nothing and is said (the engine's own message). */
  const moveEngine = async (sheet, rg, toSheet, row, col, title = "Move") => {
    const d = el.document;
    if (!d || !d.applyEdit) return false;
    let last;
    try {
      last = await d.applyEdit(JSON.stringify({ command: "moveCells", sheet, toSheet, range: `${a1(rg.r0, rg.c0)}:${a1(rg.r1, rg.c1)}`, row, col }));
    } catch (e) {
      // Whatever the engine refuses (a PivotTable, a merge, a comment, ...) is its answer: shown, never swallowed.
      await refused(e, title);
      return false;
    }
    adoptPatch(last);
    return true;
  };
  /** Paste of a cut: ONE engine move (undo step) that takes the cells, and every reference to them, to the target. */
  const moveBlock = async (cut, toSheet, row, col) => {
    const { rg } = cut;
    // Pasting a cut onto itself does nothing (and is not an edit).
    if (cut.sheet === toSheet && rg.r0 === row && rg.c0 === col) return void dropCut(false);
    // A refused move changed nothing: the cut stays pending.
    if (!(await moveEngine(cut.sheet, rg, toSheet, row, col, "Paste"))) return;
    dropCut(false);
    lastCells = lastCells && { ...lastCells, cut: true }; // a second Paste writes the cells as they are
  };
  /** Cut: copy the selection and mark it; the cells leave when the text is pasted (Ctrl+X, ribbon Cut, context menu). */
  const cutCells = () =>
    enqueue(async () => {
      // Both requests go out before any later click is flushed, so the cells marked are the ones cut.
      const [, { rg, sheet }] = await Promise.all([copyOut(), sel()]);
      if (!rg || (rg.r1 - rg.r0 + 1) * (rg.c1 - rg.c0 + 1) > 100000) return;
      const ep = await editPos();
      dropCopy();
      pendingCut = { sheet, rg, text: lastCopy, ep };
      cancelledCut = null;
      el._nxCut = { sheet, rg };
      el._nxGridSel && el._nxGridSel.repaint && el._nxGridSel.repaint();
      // Every reply that may have edited the document re-checks the cut (the unsaved-changes tracker's hook).
      if (el._d && el._d._mutationTouches) el._d._mutationTouches.add(touchCut);
    });
  // PowerPoint: with a shape selected (not text editing) the clipboard keys run the ribbon's
  // Copy / Cut / Paste commands on the shapes; while text is edited they act on the text.
  const isPptx = el.localName === "nitro-pptx";
  const isDocx = el.localName === "nitro-docx";
  const editingText = () => !!(el._nxPptxEditing && el._nxPptxEditing());
  const shapeSelected = () => isPptx && !editingText() && !!sr.querySelector(".pptx-sel");
  let shapeText = null; // plain text of the last in-deck shape copy, to tell it from text copied elsewhere
  let pptxRaw = null; // the engine's own shellAction, under the ribbon-paste clipboard read below
  const shapeCmd = (id) =>
    enqueue(async () => {
      try {
        el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
        const r = await (pptxRaw || el.shellAction.bind(el))("cmd", id);
        if (id !== "home.paste") shapeText = (r && r.t) || "";
        el._tick();
      } catch (err) {
        el._fail ? el._fail(err) : el._emitError(err);
      }
    });
  const inDeckClip = (text) => shapeText !== null && (text === shapeText || shapeText === "");
  /** Text from outside the deck pasted onto the slide: a new text box (blank text does nothing). */
  const pasteExternal = (text) =>
    enqueue(async () => {
      if (!text.trim()) return;
      try {
        await (await import("./pptx-paste-text.js")).pasteTextBox(el, text);
      } catch (err) {
        el._fail ? el._fail(err) : el._emitError(err);
      }
    });
  listen(ta, "copy", (e) => {
    if (!editable()) return;
    e.preventDefault();
    if (shapeSelected()) return void shapeCmd("home.copy");
    void copyOut();
  });
  listen(ta, "cut", (e) => {
    if (!editable()) return;
    e.preventDefault();
    if (shapeSelected()) return void shapeCmd("home.cut");
    if (isXlsx) {
      // While a cell is being edited Ctrl+X already cut text inside the editor.
      if (!editingCell()) void cutCells();
      return;
    }
    const viaKey = performance.now() - cutKeyAt < 400; // Ctrl+X already reached the keydown path
    void copyOut().then(() => !viaKey && sendKeys(["Delete"]));
  });
  /** An image pasted onto the slide (not into text), or into a Word document: one picture insert, in order with the keys before it. */
  const pasteImage = (file) =>
    enqueue(async () => {
      try {
        await (await import("./pptx-picture.js")).insertImageFiles(el, [file]);
      } catch (err) {
        el._fail ? el._fail(err) : el._emitError(err);
      }
    });
  // Dropped image files go on the slide at the drop point (the listeners must exist before the first drag).
  if (isPptx) void import("./pptx-picture.js").then((m) => m.attachDrop(el, listeners.signal, editable)).catch((err) => el._emitError(err));
  listen(ta, "paste", (e) => {
    if (!editable()) return;
    e.preventDefault();
    const text = (e.clipboardData && e.clipboardData.getData("text/plain")) || (isXlsx ? lastCopy : "");
    // An image on the clipboard wins over text, unless the text is a shape copied in this deck (those paste as shapes).
    if (isPptx && !editingText()) {
      const items = e.clipboardData && e.clipboardData.items;
      const img = items && [...items].find((i) => i.kind === "file" && i.type.startsWith("image/"));
      if (img && !(shapeText && text === shapeText)) return void pasteImage(img.getAsFile());
    }
    if (!isPptx && !isXlsx && !text) {
      const img = [...(e.clipboardData?.items || [])].find((i) => i.kind === "file" && i.type.startsWith("image/"));
      if (img) return void pasteImage(img.getAsFile());
    }
    // Shapes copied in this deck paste as shapes (the system clipboard only carries their text).
    if (isPptx && !editingText() && (!text || inDeckClip(text))) return void shapeCmd("home.paste");
    if (isPptx && !editingText()) return void pasteExternal(text);
    if (isDocx) return void (text && pasteText(text, performance.now() - plainAt < 1000 ? "text" : "", (e.clipboardData && e.clipboardData.getData("text/html")) || ""));
    if (text || (isXlsx && lastCells)) void pasteText(text);
  });
  // Text paste (docx, pptx, a cell being edited) dispatches at once like typed text; only xlsx's range paste waits (clipboard / selection reads).
  // ---- Excel's Paste Options: the paste into cells that the floating button can re-do as another paste ----
  /** The last paste into cells: where it went and what it was made from. `ep` is where the undo history was after it. */
  let lastPaste = null;
  const touchPaste = () => void checkPaste();
  /** The paste is over for the Paste Options: the button goes (an edit, a new copy, Escape). */
  const dropPaste = () => {
    if (el._d && el._d._mutationTouches) el._d._mutationTouches.delete(touchPaste);
    if (!lastPaste) return;
    lastPaste = null;
    void import("./xlsx-clip-ui.js").then((m) => m.hidePasteOptions(el)).catch(report);
  };
  /** Any edit made since the paste (typing, Delete, any engine edit, Undo) ends its options. */
  const checkPaste = async () => {
    const paste = lastPaste;
    if (!paste) return;
    try {
      const ep = await editPos();
      if (lastPaste === paste && ep !== null && ep !== paste.ep) dropPaste();
    } catch (e) {
      el._emitError(e);
    }
  };
  const refusal = (code, message) => Object.assign(new Error(message), { code });
  /**
   * One paste of `text` (the clipboard's text) at `row`, `col`: `all` (Excel's Paste: the copied cells with their formats,
   * merges and validations when this workbook made the copy, else the text) or another of the Paste options, by its name or
   * as the spec Paste Special put together (xlsx-paste-modes.js).
   * Resolves to what was written, or null when nothing was (a move of a cut, a refusal that was said).
   */
  /** Copies of an `h` by `w` block that fill a selection of `fill.rows` by `fill.cols`: as many as fit whole, else one (the engine's rule). */
  const tilesOf = (fill, h, w) => (fill && fill.rows % h === 0 && fill.cols % w === 0 ? { down: fill.rows / h, across: fill.cols / w } : { down: 1, across: 1 });
  const pasteInto = async (...args) => {
    // A paste of the copied cells is no reason to end their marks: the history position after it is the new one to compare with.
    const c = copied && args[1] === copied.text ? copied : null;
    if (c) c.pasting = true;
    try {
      return await pasteNow(...args);
    } finally {
      if (c) {
        c.ep = await editPos();
        c.pasting = false;
      }
    }
  };
  const pasteNow = async (mode, text, sheet, row, col, fill) => {
    const ours = !!lastCells && text === lastCopy;
    const spec = specOf(mode);
    const whole = ours && hasClip(lastCells) && !lastCells.cut ? lastCells : null;
    // An array formula cannot be pasted cell by cell: a paste of formulas falls back to what was typed.
    const clip = whole && whole.array && needsFormulas(spec.mode) ? null : whole;
    if (mode === "all" && ours && pendingCut && pendingCut.text === text) {
      // The clipboard still holds our own cut: the cells move.
      await moveBlock(pendingCut, sheet, row, col);
      return null; // Excel offers no Paste Options for it
    }
    if (clip) {
      const [h, w] = [clip.rows.length, clip.rows[0].length];
      const [down, across] = spec.transpose ? [w, h] : [h, w];
      const t = tilesOf(fill, down, across);
      if (!(await pasteClip(clip, spec, sheet, row, col, fill))) return null;
      return { sheet, row, col, h: down * t.down, w: across * t.across, text, ours, clipped: true, mode, fill };
    }
    if (typeof mode !== "string" || !TEXT_OPTIONS.includes(mode)) {
      const why = !ours ? "Copy cells in this workbook first, then use this Paste option." : lastCells.cut ? "Cut cells can only be moved with Paste. Copy them to use this Paste option." : whole ? "The copied cells hold an array formula: use Paste, Values, Formatting or Paste Link." : "Too many cells were copied for this Paste option. Copy fewer cells.";
      throw refusal("paste_formatting_nothing_copied", why);
    }
    if (mode === "all") {
      // The clipboard still holds our own copy: paste its formulas (relative references shift with the move) instead of the displayed text.
      const rows = ours ? lastCells.rows : parseTsv(text);
      if (!(await writeBlock(sheet, row, col, rows, ours && !lastCells.cut ? lastCells : null, true))) return null;
      return { sheet, row, col, h: rows.length, w: Math.max(1, ...rows.map((r) => r.length)), text, ours, clipped: false, mode, fill };
    }
    // Values, Formulas, Transpose: one block write, never a move of a pending cut.
    const block = pasteBlock(mode, { text, copied: lastCells, copiedText: lastCopy, parse: parseTsv });
    const rows = block.rows;
    if (!(await writeBlock(sheet, row, col, rows, block.from && !block.from.cut ? block.from : null))) return null;
    return { sheet, row, col, h: rows.length, w: Math.max(1, ...rows.map((r) => r.length)), text, ours, clipped: false, mode, fill };
  };
  /**
   * The options a paste can be re-done as: all of them for cells copied here, the ones that make sense for text from elsewhere.
   */
  const modesOf = (p) => (!p.ours ? ["all", "transpose"] : !hasClip(lastCells) || lastCells.cut ? TEXT_OPTIONS : lastCells.array ? CLIP_OPTIONS.filter((m) => m === "all" || !needsFormulas(specOf(m).mode)) : CLIP_OPTIONS);
  const infoOf = (p) => ({ range: { r0: p.row, c0: p.col, r1: p.row + p.h - 1, c1: p.col + p.w - 1 }, mode: p.mode, modes: modesOf(p) });
  /** A paste was made: remember it for the Paste Options and show the button. */
  const afterPaste = async (paste) => {
    paste.ep = await editPos();
    lastPaste = paste;
    if (el._d && el._d._mutationTouches) el._d._mutationTouches.add(touchPaste);
    (await import("./xlsx-clip-ui.js")).showPasteOptions(el, infoOf(paste), repaste);
  };
  /**
   * Paste Options' choice: the paste is taken back and the chosen one made in its place, so the two are never both on the
   * undo stack (one Undo returns to before the first paste). A choice that is refused leaves the first paste as it was.
   */
  const repaste = (mode) =>
    new Promise((resolve, reject) => {
      void enqueue(async () => {
        try {
          const paste = lastPaste;
          if (!paste || (await editPos()) !== paste.ep) return void resolve(null);
          // What would be refused before anything changes is refused now (Transpose of formulas), so no undo is needed.
          if (!paste.clipped && (mode === "formulas" || mode === "values" || mode === "transpose")) pasteBlock(mode, { text: paste.text, copied: lastCells, copiedText: lastCopy, parse: parseTsv });
          await el.shellAction("cmd", "edit.undo");
          let next = null;
          let refusedBy = null;
          try {
            next = await pasteInto(mode, paste.text, paste.sheet, paste.row, paste.col, paste.fill);
          } catch (e) {
            refusedBy = e;
          }
          // Refused (nothing was written): the undone paste comes back.
          if (!next) await el.shellAction("cmd", "edit.redo");
          // The undo and the new paste were edits: the paste now on the sheet (the chosen one, or the first again) is the one the button belongs to.
          const now = next || paste;
          now.ep = await editPos();
          lastPaste = now;
          if (el._d && el._d._mutationTouches) el._d._mutationTouches.add(touchPaste);
          if (refusedBy) {
            if (!/^paste_/.test(refusedBy.code || "")) throw refusedBy;
            await refused(refusedBy, "Paste Options");
          }
          resolve(infoOf(now));
        } catch (e) {
          if (e && /^paste_/.test(e.code || "")) {
            await refused(e, "Paste Options").catch(report);
            return void resolve(null);
          }
          reject(e);
        }
      });
    });
  const pasteText = (text, mode, html) => {
    if (isXlsx && !editingCell()) {
      return enqueue(async () => {
        const { rg, sheet } = await sel();
        if (!rg) return;
        await checkCut(); // an edit since the cut cancels it
        if (cancelledCut !== null && text === cancelledCut) return; // the cancelled cut has nothing left to paste
        let paste;
        try {
          // A selection of several cells is filled with copies of the block when it is a whole multiple of it (within what a copy holds).
          const cells = (rg.r1 - rg.r0 + 1) * (rg.c1 - rg.c0 + 1);
          const fill = cells > 1 && cells <= 100000 ? { rows: rg.r1 - rg.r0 + 1, cols: rg.c1 - rg.c0 + 1 } : undefined;
          paste = await pasteInto(mode || "all", text, sheet, rg.r0, rg.c0, fill);
        } catch (err) {
          // A refusal is an answer: nothing was written.
          if (err && err.code === "paste_formatting_nothing_copied") return void (await refused(err, "Paste Special"));
          if (err && /^paste_/.test(err.code || "")) return void pasteFail(err);
          throw err;
        }
        // What the Paste Special dialog put together is none of the button's options.
        if (paste && typeof paste.mode === "string") await afterPaste(paste);
      });
    }
    const job = isXlsx ? () => pasteCellEdit(text) : isDocx ? () => (el._nxInTurn ? el._nxInTurn(() => pasteDocx(text, mode, html)) : pasteDocx(text, mode, html)) : () => pastePptx(text);
    return slowJobs ? enqueue(job) : job().catch(report);
  };
  /** Control characters the engine dropped from a paste are said so, never silently. */
  const warnRemoved = (r) => {
    const n = (r && r.removedControlChars) || 0;
    if (n > 0) el.dispatchEvent(new CustomEvent("warning", { detail: { code: "paste_control_chars_removed", removedControlChars: n, message: `${n} control character(s) were removed from the pasted text` }, bubbles: true, composed: true }));
  };
  /** A refused paste is an answer, not a crash: report it without taking the viewer down. */
  const pasteFail = (err) => (err && /^paste_/.test(err.code) ? el._emitError(err) : el._fail ? el._fail(err) : el._emitError(err));
  /** Send one paste op, then apply the reply the way a handled key's is (chrome patch, repaint). */
  const pasteOp = async (op, arg) => {
    el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
    let r;
    try {
      r = await el.shellAction(op, JSON.stringify(arg));
    } catch (err) {
      return void pasteFail(err);
    }
    if (el._ch) applyChromePatch(el._ch, r);
    warnRemoved(r);
    return r;
  };
  /** PowerPoint: the text replaces the selection (or goes in at the caret) as ONE engine command, in order with the keys typed before it. */
  const pastePptx = (text) => {
    const run = async () => {
      // A word or line just selected by a double or triple click is still being told to the engine: it lands first.
      if (el._nxPptxSynced) await el._nxPptxSynced();
      const r = await pasteOp("pptx-paste", { text, at: (el._nxPptxAt && el._nxPptxAt()) || null });
      if (r && el._nxPptxAfterPaste) el._nxPptxAfterPaste(r.k);
      el._tick();
    };
    const keys = el._nxPptxKeys;
    return keys ? keys.order(run) : run();
  };
  /** Excel: a paste into a cell in edit mode inserts the whole text at the caret in one operation; its line breaks stay in the cell. */
  const pasteCellEdit = async (text) => {
    await pasteOp("xlsx-edit-paste", { text });
    el._tick();
  };
  /**
   * The text with its look: what this document's own Copy took, when the clipboard still holds it, else the HTML beside
   * the text. Null pastes the text alone (Keep Text Only, or nothing better came along).
   */
  const richOf = async (text, mode, html) => {
    if (mode === "text") return null;
    const same = (a, b) => a.replace(/\r\n?/g, "\n") === b.replace(/\r\n?/g, "\n");
    const own = el._nxWordCopy;
    if (own && own.d === el._d && same(own.text, text)) {
      const rich = await own.rich;
      if (rich) return rich;
    }
    return html ? (await import("./docx-clip.js")).fromHtml(html) : null;
  };
  /** Word: the whole text replaces the selection as ONE engine command (one undo step, one repaint). */
  const pasteDocx = async (text, mode, html) => {
    el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
    const s = el._nxSelectionArg && el._nxSelectionArg();
    const r = await el.shellAction("docx-paste", JSON.stringify({ text, sel: (s && s.selection) || null, rich: await richOf(text, mode, html) }));
    if (el._ch) applyChromePatch(el._ch, r);
    // Word maps VT to a line break and FF to a page break; other control characters are dropped, and said so.
    warnRemoved(r);
    if (el._nxAfterPaste) el._nxAfterPaste(r && r.k);
    el._tick();
  };
  el._nxpPaste = pasteText;
  /** A Paste command (ribbon, menu, key): the browser clipboard's text, or the last copy where the browser keeps it to itself. */
  const pasteCommand = async (mode) => {
    let text = "";
    try {
      text = await navigator.clipboard.readText();
    } catch (err) {
      // Denied or unsupported: the last in-app copy still pastes; with none, say so instead of pasting nothing.
      if (!lastCopy) return void (await import("./clipboard-denied.js")).report(el, err, "paste");
    }
    await pasteText(text || lastCopy, mode);
  };
  if (isXlsx) {
    // Drag-move (xlsx-drag-move.js): the same engine writes a cut-paste and a paste make, one undo step each.
    el._nxClip = {
      /** `moveCells`: true when moved, false when refused (said). */
      move: moveEngine,
      /** Ctrl+drag: the selected cells copied to `row`, `col` as `pasteCells` (true when written, false when refused and said). */
      copyTo: async (row, col) => {
        el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
        const r = await el._d.shellAction("copy", "");
        const clip = r && r.cells;
        if (!hasClip(clip) || clip.array) {
          await refused(refusal("drag_copy_unsupported", "These cells cannot be copied by dragging yet (an array formula is in them, or there are too many). Use Copy and Paste."), "Copy");
          return false;
        }
        return pasteClip(clip, specOf("all"), clip.sheet, row, col);
      },
      /** What Paste Special can offer: `cells` (everything), `array` (no formulas) or `text`. */
      kind: () => (!hasClip(lastCells) || lastCells.cut ? "text" : lastCells.array ? "array" : "cells"),
      /** The Paste Special dialog's OK: one paste as `spec` says. */
      pasteSpecial: (spec) => pasteCommand(spec),
    };
  }
  if (isXlsx) {
    // Ribbon / embedded toolbar Cut and Paste arrive as shellAction("cmd", id); they need the browser clipboard.
    const shell = el.shellAction.bind(el);
    el.shellAction = async (op, arg) => {
      if (op === "cmd" && arg === "home.cut") return void (await cutCells());
      // Ctrl+C, the ribbon and the menu's Copy arrive as the command: the same copy op, so the cells (formats, merges) are remembered for Paste.
      if (op === "cmd" && arg === "home.copy") return shell("copy", "").then(rememberCopy);
      if (op === "cmd" && (arg === "home.format-copy" || arg === "home.format-painter")) painterNewer = true;
      // Paste Formatting (Home > Paste, and Ctrl+Shift+V while the copied cells are the newest copy): formats only, one undo step.
      // Ctrl+Shift+V after Copy Formatting (Format Painter) still paints what the painter holds.
      const pasteFormats = arg === "home.paste-formatting" || (arg === "home.format-paste" && !painterNewer && hasClip(lastCells));
      if (op === "cmd" && (arg === "home.paste" || PASTE_MODES[arg] || pasteFormats)) return void (await pasteCommand(pasteFormats ? "formats" : PASTE_MODES[arg]));
      let r;
      try {
        r = await shell(op, arg);
      } catch (err) {
        // A refused Font box value or Table Design change: say why in a message box, and still raise the error.
        if (op === "cmd" && err && typeof err.code === "string") {
          const { refusalTitle, showRefusal } = await import("./xlsx-refusal.js");
          const title = refusalTitle(arg, err.code);
          if (title) void showRefusal(el, title, err);
        }
        throw err;
      }
      return op === "copy" ? rememberCopy(r) : r;
    };
  }

  // Every shape copy or cut (keys, ribbon, menu) announces its text here, whichever path ran it.
  if (isPptx) el.addEventListener("nitro-copy", (e) => (shapeText = e.detail || ""), { signal: listeners.signal });
  if (isPptx) {
    // Ribbon / context-menu Paste read the system clipboard themselves; Copy and Cut tell which text is ours.
    const shell = (pptxRaw = el.shellAction.bind(el));
    el.shellAction = async (op, arg) => {
      if (op !== "cmd" || editingText()) return shell(op, arg);
      if (arg === "home.paste") {
        let text;
        try {
          text = await navigator.clipboard.readText();
        } catch (err) {
          // Denied or unsupported: a shape copied in this deck still pastes; with none, say so.
          if (shapeText === null) return void (await import("./clipboard-denied.js")).report(el, err, "paste");
          return shell(op, arg);
        }
        if (!text || inDeckClip(text)) return shell(op, arg);
        return void (await pasteExternal(text));
      }
      return shell(op, arg);
    };
  }

  if (isDocx) {
    // The Paste button and its menu read the system clipboard themselves: text with its look, or the text alone.
    const shell = el.shellAction.bind(el);
    el.shellAction = async (op, arg) => {
      if (op !== "cmd" || !/^(home\.)?paste(-text)?$/.test(arg)) return shell(op, arg);
      const cb = navigator.clipboard;
      let text = "";
      let html = "";
      try {
        if (arg !== "home.paste-text" && cb.read) {
          for (const item of await cb.read()) {
            const get = async (type) => (item.types.includes(type) ? (await item.getType(type)).text() : "");
            text ||= await get("text/plain");
            html ||= await get("text/html");
            const image = item.types.find((t) => t.startsWith("image/"));
            if (!text && image) return void (await pasteImage(new File([await item.getType(image)], "image", { type: image })));
          }
        } else text = await cb.readText();
      } catch (err) {
        // Denied or unsupported: the last copy in this document still pastes; with none, say so instead of pasting nothing.
        if (!el._nxWordCopy) return void (await import("./clipboard-denied.js")).report(el, err, "paste");
        text = el._nxWordCopy.text;
      }
      if (text) await pasteText(text, arg === "home.paste-text" ? "text" : "", html);
    };
  }

  el._detachInput = () => {
    listeners.abort(); st.remove(); ta.remove();
    el.shellAction = originalAction;
    el._nxp = 0; el._nxpTa = null; el._nxpPaste = null; el._nxpHoldsCells = null; el._nxClip = null;
    dropPaste();
  };
}
