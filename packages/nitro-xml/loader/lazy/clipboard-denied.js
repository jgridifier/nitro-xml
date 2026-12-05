// SPDX-License-Identifier: MIT
// The system clipboard refused a write (permission, or no secure context). The copy itself still worked
// inside the document (shapes paste from the engine's own clipboard); say so through the error event
// rather than failing silently.
export function report(el, cause) {
  el._emitError(
    Object.assign(new Error("The system clipboard refused the copy: " + ((cause && cause.message) || cause)), {
      name: "NitroError",
      code: "clipboard_denied",
    }),
  );
}
