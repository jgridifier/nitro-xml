// SPDX-License-Identifier: MIT
// Routes the xlsx rule dialogs: Home > Conditional Formatting > Manage Rules… (`home.cf-manage`) and Data > Data
// Validation… (`data.validation`). Both are dialogs the loader owns, so the command never reaches the engine; the
// dialogs themselves are separate lazy chunks, imported on first use.
export function attach(el) {
  if (el._nxRules || el.localName !== "nitro-xlsx") return;
  el._nxRules = 1;
  const inner = el.shellAction.bind(el);
  const fail = (e) => el._emitError(e);
  el.shellAction = async (op, arg) => {
    if (op === "cmd" && arg === "home.cf-manage") {
      await import("./xlsx-cf-manager.js").then((m) => m.open(el)).catch(fail);
      return {};
    }
    if (op === "cmd" && arg === "data.validation") {
      await import("./xlsx-dv-dialog.js").then((m) => m.open(el)).catch(fail);
      return {};
    }
    return inner(op, arg);
  };
}
