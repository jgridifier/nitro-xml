// SPDX-License-Identifier: MIT
// A clean save preserves the original ZIP, already retained by the WASM handle.
// Once an edit-capable command runs, serialize the model, including undo/redo. A drag (a chart moved by the mouse) is no
// command of the page's: the undo history says that it changed something.
// Keep byte copying and transfer off the initial viewer load path.
export function postSave(handle, worker, type, dirty) {
  const original = type === "original-bytes";
  // A text edit's measured autofit height is not in the model yet: tell the host to tick and ask again.
  const rp = original ? 0 : handle.refitPending | 0;
  const rs = original ? "" : handle.refitOtherSlides || "";
  if (rp || rs) return worker.postMessage({ type: "saved", rp, rs, rc: handle.refitCommits | 0 });
  // The cell being typed is saved with the rest, and its editor stays open (#572).
  const typed = !original && handle.commitForSave();
  const bytes = new Uint8Array(
    original || !(dirty || handle.editPosition()) ? handle.takePackageBytes() : handle.saveDocument(),
  );
  // `ep`: where the undo history stood when these bytes were made (the unsaved-changes baseline).
  worker.postMessage({ type: original ? type : "saved", bytes, ep: handle.editPosition() }, [bytes.buffer]);
  // Paint the cells that depend on it.
  if (typed) worker.postMessage({ type: "calc", p: -1, r: 1 });
}
