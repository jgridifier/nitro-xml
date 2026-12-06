// SPDX-License-Identifier: MIT
// The system clipboard refused a write (permission, or no secure context) or a read. A refused copy still worked
// inside the document (shapes paste from the engine's own clipboard); a refused read with no in-app copy to fall
// back on pastes nothing. Say so through the error event rather than failing silently.
// `action`: "copy" (the default) or "paste".
export function report(el, cause, action = "copy") {
  el._emitError(
    Object.assign(new Error(`The system clipboard refused the ${action}: ` + ((cause && cause.message) || cause)), {
      name: "NitroError",
      code: "clipboard_denied",
    }),
  );
}
