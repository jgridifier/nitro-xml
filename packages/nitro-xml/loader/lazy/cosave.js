// SPDX-License-Identifier: MIT
// Saving to shared storage (OneDrive, SharePoint, any store with version tags) (#698). The host
// owns the network call, sign-in, retries and locks; the element owns the version tag it opened,
// the base copy a merge needs, and the merge. See docs/co-editing.md.
import { mergeDocx, mergePptx, mergeXlsx } from "./merge.js";

const XLSX = /\.(xlsx|xlsm|xltx|xltm)$/i;
const DOCX = /\.(docx|docm|dotx|dotm)$/i;
const PPTX = /\.(pptx|pptm|potx|potm)$/i;
const fail = (message, code, extra) => Object.assign(new Error(message), { name: "NitroError", code }, extra);
const copy = (b) => new Uint8Array(b instanceof Uint8Array ? b : new Uint8Array(b));
const emit = (el, type, detail) => el.dispatchEvent(new CustomEvent(type, { detail, bubbles: true, composed: true }));

const CONFLICT = [409, 412];
const LOCKED = 423;

/** The storage's answer to a save: a fetch `Response`, or `{ ok, status, versionTag, conflict, locked }`. */
function outcome(res) {
  const status = typeof res?.status === "number" ? res.status : 0;
  const locked = res?.locked === true || status === LOCKED;
  const conflict = !locked && (res?.conflict === true || CONFLICT.includes(status));
  const ok = !conflict && !locked && res?.ok !== false && !(status >= 400);
  const header = (name) => (typeof res?.headers?.get === "function" ? res.headers.get(name) : null);
  // Seconds only: the date form of Retry-After is left to the host.
  const after = Number(header("Retry-After") || NaN);
  return { ok, conflict, locked, status, versionTag: res?.versionTag ?? header("ETag") ?? null, retryAfter: after >= 0 ? after : null };
}

/** A storage client that throws (the Graph SDK does, with `statusCode`) answers a stale or locked save too. */
async function ask(put, bytes, info) {
  try {
    return await put(bytes, info);
  } catch (e) {
    const status = e?.statusCode ?? e?.status;
    if (status === LOCKED || CONFLICT.includes(status)) return { status, headers: e.headers };
    throw e;
  }
}

function live(el) {
  const d = el._d;
  if (!d || !d.save) throw fail("No document is open", "no_document");
  return d;
}

/**
 * Save through `put(bytes, { versionTag, name })`, which writes to storage with the version tag
 * (for example as `If-Match`). A precondition failure fires `nitro-conflict` and rejects with
 * `save_conflict`. A locked file (423: OneDrive and SharePoint answer this while a colleague has it
 * open in Office) fires `nitro-locked` and rejects with `save_locked`: nothing is wrong with the
 * copy, so the edits stay unsaved and the host saves again later. Success remembers the new version
 * tag and the saved bytes as the merge base.
 */
export async function saveVersion(el, put) {
  if (typeof put !== "function") throw fail("saveVersion needs a put(bytes, info) function", "bad_argument");
  const d = live(el);
  if (el._readonly) throw fail("The document is read-only", "read_only");
  const versionTag = el._versionTag ?? null;
  const name = d._name || "";
  const bytes = await d.save();
  const r = outcome(await ask(put, bytes, { versionTag, name }));
  if (r.locked) {
    emit(el, "nitro-locked", { versionTag, name, status: r.status || LOCKED, retryAfter: r.retryAfter, mine: bytes });
    throw fail("The file is open somewhere else, so storage does not take a save now", "save_locked", { versionTag, retryAfter: r.retryAfter, mine: bytes });
  }
  if (r.conflict) {
    emit(el, "nitro-conflict", { versionTag, name, status: r.status || 412, mine: bytes });
    throw fail("The file changed in storage since it was opened", "save_conflict", { versionTag, mine: bytes });
  }
  if (!r.ok) throw fail(`The save failed (${r.status})`, "save_failed", { status: r.status });
  el._versionTag = r.versionTag;
  el._mergeBase = bytes;
  el._dT?.saved(bytes);
  emit(el, "nitro-save", bytes);
  return { bytes, versionTag: r.versionTag };
}

/**
 * Merge the newer copy in storage (`theirs`) with the open document's edits, show the result and
 * keep its edits unsaved. `versionTag` is the newer copy's tag, used by the next `saveVersion`.
 * Excel workbooks, Word documents and PowerPoint decks.
 */
export async function mergeRemote(el, theirs, opts = {}) {
  const d = live(el);
  const name = d._name || "";
  const merge = XLSX.test(name) || el.localName === "nitro-xlsx" ? mergeXlsx
    : DOCX.test(name) || el.localName === "nitro-docx" ? mergeDocx
    : PPTX.test(name) || el.localName === "nitro-pptx" ? mergePptx : null;
  if (!merge) throw fail("Only Excel, Word and PowerPoint files can merge", "merge_unsupported");
  if (!theirs || typeof theirs.byteLength !== "number") throw fail("mergeRemote needs the newer file's bytes", "bad_argument");
  const prefer = opts.prefer ?? el.conflictPrefer ?? "theirs";
  const base = el._mergeBase ?? (await d._ensureOriginalBytes());
  const mine = await d.save();
  const { bytes, report } = await merge(base, mine, theirs, { ...opts, prefer });
  await el.reload(bytes, { keepPosition: true });
  el._mergeBase = copy(theirs);
  if ("versionTag" in opts) el._versionTag = opts.versionTag ?? null;
  // Their copy alone needs no save; anything of ours in it does.
  if (report.result !== "theirs") el._dT?.force();
  emit(el, "nitro-merge", report);
  return report;
}
