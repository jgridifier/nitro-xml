// SPDX-License-Identifier: MIT
import {
  checkInputSize,
  isSupportedExtension as ok,
  PACKAGE_LIMIT_CODES,
  UNSUPPORTED_BROWSER_MESSAGE as UB,
  UNSUPPORTED_FORMAT_MESSAGE as UF,
} from "../formats.js";
import { makeRequest } from "./request.js";
import { applyChromePatch } from "./chrome-patch.js";
import { wasmSupported as ws, unsupportedBrowserError as ube } from "../bootstrap.js";
import { WorkerDocument as WD } from "../worker-host.js";
import { _fd } from "../font-source.js";
import { announce, resetRepairState } from "./repair-event.js";
// Host-facing load events (nitro-loadstart / -progress / -ready / -load / -error). Lazy: never in the eager loader.
const CORRUPT = ["invalid_archive", "size_mismatch", "missing_part", "parse", "duplicate_part", "unsafe_part_name", "overlapping_entries"];
const emit = (el, type, detail) => el.dispatchEvent(new CustomEvent(type, { detail, bubbles: true, composed: true }));
/** Stable host-facing code: password_protected, corrupt, over_limit; anything else keeps its loader code. */
export function errorCode(e) {
  const c = e && e.code;
  if ((c === "unsupported_format" && e.message === "encrypted") || c === "encrypted_entry") return "password_protected";
  if (PACKAGE_LIMIT_CODES.includes(c)) return "over_limit";
  if (CORRUPT.includes(c)) return "corrupt";
  return c || "unknown";
}
export function nitroError(el, e) {
  emit(el, "nitro-error", { code: errorCode(e), message: (e && e.message) || String(e) });
}
export function abortError(signal) {
  const r = signal && signal.reason;
  const e = r && r.name === "AbortError" ? r : new DOMException("The operation was aborted.", "AbortError");
  if (!e.code || e.code === DOMException.ABORT_ERR) Object.defineProperty(e, "code", { value: "aborted", configurable: true });
  return e;
}
const scheduleRaf = (fn) =>
  typeof requestAnimationFrame === "function" ? requestAnimationFrame(fn) : setTimeout(fn, 0);
const cancelRaf = (id) => {
  if (!id) return;
  if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(id);
  else clearTimeout(id);
};
/** One load's event channel. Progress is coalesced to at most one event per animation frame. */
function loadEvents(el) {
  let pending = null, raf = 0, frameBusy = false, frameResetRaf = 0;
  const markFrame = () => {
    frameBusy = true;
    cancelRaf(frameResetRaf);
    frameResetRaf = scheduleRaf(() => { frameResetRaf = 0; frameBusy = false; });
  };
  const emitPending = () => {
    cancelRaf(raf);
    raf = 0;
    const d = pending;
    pending = null;
    if (d) {
      markFrame();
      emit(el, "nitro-progress", d);
    }
  };
  return {
    started: false,
    start(name, bytes) {
      if (this.started) return;
      this.started = true;
      emit(el, "nitro-loadstart", { name, bytes });
    },
    progress(m) {
      pending = { phase: m.phase, loaded: m.loaded, total: m.total };
      raf ||= scheduleRaf(() => { raf = 0; emitPending(); });
    },
    async flush(signal) {
      if (!pending) return;
      if (frameBusy) {
        await new Promise((r) => {
          const onAbort = () => { cancelRaf(id); r(); };
          const id = scheduleRaf(() => { signal?.removeEventListener("abort", onAbort); r(); });
          signal?.addEventListener("abort", onAbort, { once: true });
        });
        if (signal?.aborted) return;
      }
      emitPending();
    },
    cancel() {
      cancelRaf(raf);
      cancelRaf(frameResetRaf);
      raf = frameResetRaf = 0;
      frameBusy = false;
      pending = null;
    },
    emit: (type, detail) => emit(el, type, detail),
  };
}
/** Paint the first page/sheet/slide, then report it. False when a newer load replaced `d`. */
async function ready(el, d, ev) {
  await d.tick();
  if (d !== el._d) return false;
  await ev.flush();
  if (d !== el._d) return false;
  ev.emit("nitro-ready", {});
  return true;
}
/** Resolve once every sheet/page/slide has been materialized and measured, then report it. */
async function loaded(el, d, ev) {
  const deadline = performance.now() + 120000;
  for (;;) {
    await d.tick();
    await d._refining;
    if (d !== el._d) return;
    if (d._t !== false && d._positionReady !== false && !d._measureCount && !d._outlineCount) break;
    if (performance.now() > deadline) {
      throw Object.assign(new Error("Document did not finish loading"), { code: "NITRO_TIMEOUT", limit: 120000 });
    }
    await new Promise((r) => scheduleRaf(r));
  }
  ev.emit("nitro-load", {});
}
// A failed prefetch is not an error yet: the step that needs the chunk imports it again and reports it there.
const later = () => {/* see above */};
/** Fetch, while the worker opens the file, the chunks that the first paint and the shell wiring need. They used
 * to be fetched one after another once the file was open, a network round trip each before anything showed.
 * `paintOnly` leaves out the ribbon's pieces (`ha.js`), which the buffer open fetches once the file is in. */
function warmChunks(el, paintOnly) {
  const ed = el._readonly === false;
  const all = [import("./worker-host-tick.js"), import("./wp.js"), import("./paint-frame.js"), import("./dh.js")];
  // Each element's own pieces (its `_ao`): imported one after another once the file was open, after the engine
  // had downloaded, so every one of them added a round trip to the first paint (#1399).
  if (el._ok("a.pptx")) {
    all.push(import("./pptx-slideshow.js"), import("./pptx-show-builds.js"), import("./pptx-show-transition.js"));
    if (ed) all.push(import("./pptx-caret.js"), import("./pptx-live.js"), import("./pptx-picture.js"), import("./spell.js"));
  } else if (el._ok("a.docx")) {
    all.push(import("./docx-pages.js"));
    if (ed) all.push(import("./docx-caret.js"), import("./spell.js"));
  } else if (el._ok("a.xlsx")) all.push(import("./xlsx-grid-style.js"), import("./xlsx-grid-css.js"), import("./gridlines.js"));
  for (const p of all) p.catch(later);
  if (el._ch && !paintOnly) import("./ha.js").then((m) => m.chunks(el)).catch(later);
}
// One load's event channel travels from loadUrl/loadFile into loadBuffer without widening the public options.
const EV = Symbol("nitro-load-events");
// An aborted load is the host's own doing: it rejects with AbortError and leaves the element as it was.
const bail = (el, signal, e, ev) => {
  ev?.cancel();
  if (signal?.aborted) return abortError(signal);
  el._fail(e);
  return e;
};
const guard = (signal) => { if (signal?.aborted) throw abortError(signal); };
/** Read the body, reporting progress to the load events and the loading skeleton (`el._pg`, set by states.js). */
async function readBody(el, r, total, ev, signal) {
  if (!r.body) return r.arrayBuffer();
  const reader = r.body.getReader();
  const onAbort = () => reader.cancel(abortError(signal));
  signal?.addEventListener("abort", onAbort, { once: true });
  let buf = new Uint8Array(total > 0 ? total : 1 << 20), n = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      guard(signal);
      if (done) break;
      try { checkInputSize(n + value.length); }
      catch (e) { await reader.cancel(); throw e; }
      if (n + value.length > buf.length) {
        const grown = new Uint8Array(Math.max(buf.length * 2, n + value.length));
        grown.set(buf.subarray(0, n));
        buf = grown;
      }
      buf.set(value, n);
      n += value.length;
      ev.progress({ phase: "download", loaded: n, total });
      el._pg && el._pg(n, total);
    }
  } finally { signal?.removeEventListener("abort", onAbort); }
  return n === buf.length ? buf.buffer : buf.slice(0, n).buffer;
}
export async function loadFile(el, f, n, opts = {}) {
  const { signal } = opts;
  try {
    guard(signal);
    checkInputSize(f.size);
    n = n || f.name || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    el._st("loading");
    warmChunks(el, true);
    await el.loadBuffer(await f.arrayBuffer(), n, opts);
  } catch (e) { throw bail(el, signal, e); }
  finally { el._rt = () => el.loadFile(f, n, opts); }
}
export async function loadUrl(el, u, opts = {}) {
  const { signal } = opts;
  const ev = loadEvents(el);
  try {
    guard(signal);
    if (!ws()) throw ube();
    const n = u.split("?")[0].split("#")[0].split("/").pop() || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    el._st("loading");
    // Fetch the first paint's pieces while the file downloads, not after: a big file took longer than the engine
    // (#1399). The file goes first, and the ribbon's pieces wait for it: over HTTP/1.1 the browser opens six
    // connections, and the whole set queued ahead of the file and the engine made a small file slower.
    const rp = makeRequest(opts)(u, { signal });
    warmChunks(el, true);
    const r = await rp;
    if (!r.ok) throw Object.assign(new Error("fetch failed: " + r.status), { code: "fetch_failed", status: r.status });
    const total = Number(r.headers.get("content-length")) || 0;
    checkInputSize(total);
    ev.start(n, total);
    const bytes = await readBody(el, r, total, ev, signal);
    await ev.flush(signal);
    guard(signal);
    const tag = "versionTag" in opts ? opts.versionTag : r.headers?.get?.("ETag");
    await loadBuffer(el, bytes, n, { ...opts, versionTag: tag ?? null, [EV]: ev });
  } catch (e) { throw bail(el, signal, e, ev); }
  finally { el._rt = () => el.loadUrl(u, opts); }
}
export async function loadBuffer(el, b, n = "", opts = {}) {
  const { signal } = opts;
  const ev = opts[EV] || loadEvents(el);
  // Once the new document is on screen an abort can no longer undo it, so it is no longer an abort.
  let committed = false;
  try {
    guard(signal);
    if (!ws()) {
      el._show(UB);
      throw ube();
    }
    if (n && !el._ok(n) && !ok(n)) {
      el._show(UF);
      throw Object.assign(new Error(UF), { code: "unsupported_format" });
    }
    ev.start(n, b.byteLength);
    el._surf();
    warmChunks(el);
    // With a signal the previous document stays live until the new one has opened.
    const prev = el._d;
    if (!signal) {
      el._stk != "loading" && el._st("loading");
      prev && prev.dispose();
      el._d = null;
    }
    // Host safety limits (`el.limits`) ride the fonts array as one `{limits}` entry: font loading ignores it
    // and the worker applies it before the open (lazy/load-fonts.js), so the eager loader gains no bytes.
    const fl = el.limits ? [...(el.fonts ?? _fd.f ?? []), { limits: el.limits }] : el.fonts;
    const d = new WD({ canvas: el._c, root: el._r, name: n, fonts: fl });
    d.onError = (e) => { if (d === el._d) el._fail(e); };
    // A resource that cannot be prepared (a metafile image) is reported, but the document stays open.
    d.onAssetError = (e) => { if (d === el._d) el._emitError(e); };
    resetRepairState(el);
    // Track Changes belongs to each document: it starts from the file's own setting unless the host set one (#1073).
    if (!el._tcHost) el._tc = undefined;
    // The chrome is replaced from several paths (frames, shell actions, position); watch it rather than hook each.
    if (el._ch && !el._rpo) (el._rpo = new MutationObserver(() => announce(el._ch))).observe(el._ch, { childList: true, subtree: true });
    d.onChrome = (h) => {
      if (el._ch && h) applyChromePatch(el._ch, { h });
    };
    d.onProgress = (m) => (m.warning ? el._emitError(Object.assign(new Error(m.warning.message), { code: m.warning.code })) : ev.progress(m));
    // With a signal, WorkerDocument.open terminates the worker on abort, even while it is busy parsing.
    try {
      await d.open(b, n, { readonly: el._readonly !== false, signal });
      guard(signal);
    } catch (e) {
      d.dispose();
      if (signal?.aborted) throw abortError(signal);
      throw e;
    } finally { d.onProgress = null; }
    if (signal) {
      el._clr();
      prev && prev.dispose();
    }
    el._d = d;
    // The storage version this copy came from (#698): `saveVersion` sends it, `mergeRemote` starts from these bytes.
    el._versionTag = opts.versionTag ?? null;
    el._mergeBase = null;
    // A paint still awaiting the replaced document can never finish; drop its claim so the new one paints.
    el._raf = el._rr = el._rd = 0;
    committed = true;
    el._openingPosition = true;
    try {
      await el._ao();
      if (opts.position && el.setPosition) await el.setPosition(opts.position);
    } finally { el._openingPosition = false; }
    (globalThis.requestAnimationFrame || setTimeout)(() => el._fit(el._rzo));
    el._tick();
    el._clr();
    if (opts.focus || el.autofocus) el._v?.focus();
    // Milestones follow the first paint; loadBuffer itself resolves as soon as the document is open.
    void ready(el, d, ev)
      .then((current) => {
        return current && loaded(el, d, ev);
      })
      .catch((e) => { if (d === el._d) el._fail(e); });
  } catch (e) { throw bail(el, committed ? undefined : signal, e, ev); }
}
