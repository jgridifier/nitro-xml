// SPDX-License-Identifier: MIT
import { trackDirty } from "./ribbon/dirty.js";
import { getSel } from "./s.js";

// Where an edit burst landed, from the pre-edit selection (xlsx Enter moves the cursor off the edited cell).
function editEvent(sel) {
  if (!sel) return null;
  if (sel.format === "xlsx") {
    return sel.range ? { format: "xlsx", kind: "cell-range", target: { sheet: sel.sheet, sheetIndex: sel.sheetIndex, range: sel.range } } : null;
  }
  if (sel.format === "docx") {
    return sel.start ? { format: "docx", kind: "paragraph-range", target: { startParagraph: sel.start.paragraph, endParagraph: sel.end.paragraph } } : null;
  }
  return sel.shapeId ? { format: "pptx", kind: "shape", target: { slide: sel.slide, shapeId: sel.shapeId } } : null;
}

// Snapshot synchronously on the first key/clipboard event of a burst so the worker reads the
// selection before that edit is applied.
function armEdit(el) {
  if (!el._eA) el._eA = getSel(el, false);
}

async function emitEdit(el, edited) {
  const armed = el._eA;
  el._eA = null;
  if (!armed) return;
  try {
    const sel = await armed;
    if (!edited) return;
    const ev = editEvent(sel);
    if (ev) el.dispatchEvent(new CustomEvent("nitro-edit", { detail: ev, bubbles: true, composed: true }));
  } catch (e) {
    const err = Object.assign(new Error(`nitro-edit: ${e && e.message}`), { code: "edit_target_failed", cause: e });
    el.dispatchEvent(new CustomEvent("error", { detail: err, bubbles: true, composed: true }));
  }
}

export async function attach(el) {
  const proto = Object.getPrototypeOf(el);
  if (!Object.getOwnPropertyDescriptor(proto, "dirty")) {
    Object.defineProperty(proto, "dirty", {
      get() { return !!this._dy; },
      configurable: true,
    });
  }
  if (el._dT) {
    if (el._dirtyDoc !== el.document) {
      el._dirtyDoc = el.document;
      el._eA = null;
      await el._dT.rebase(true);
      el._dy = false;
    }
    return;
  }
  const origSave = proto.save;
  el.save = async function() {
    await this._nxpCommit?.();
    const bytes = await origSave.call(this);
    this._dT?.saved(bytes);
    return bytes;
  };
  el._dT = trackDirty(el, (d) => {
    el._dy = d;
    el.dispatchEvent(new CustomEvent("nitro-change", {
      detail: { dirty: d }, bubbles: true, composed: true,
    }));
  }, (edited) => emitEdit(el, edited));
  for (const e of ["keydown", "paste", "cut"]) el.addEventListener(e, () => armEdit(el), true);
  el._dirtyDoc = el.document;
  await el._dT.rebase(true);
  el._dy = false;
}
