// SPDX-License-Identifier: MIT
// Routes the xlsx rule dialogs: Home > Conditional Formatting > Manage Rules… (`home.cf-manage`) and Data > Data
// Validation… (`data.validation`), plus the table commands (Ctrl+T `insert.table`, `home.format-as-table[=Style]`,
// `table.convert-to-range`), the Data Tools and What-If dialogs (`xlsx-data-tools.js`), Protect Sheet (`xlsx-protect.js`) Insert > Sparklines (`xlsx-sparklines.js`) the PivotTable commands (`xlsx-pivot-tools.js`) and the slicer ones (`xlsx-slicer.js`). All are dialogs the loader owns, so the command never reaches the engine; the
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
    if (op === "cmd" && /^data\.(text-to-columns|remove-duplicates|subtotal|goal-seek|data-table)$/.test(arg)) {
      await import("./xlsx-data-tools.js").then((m) => m.open(el, arg)).catch(fail);
      return {};
    }
    if (op === "cmd" && arg === "file.new") {
      await import("./blank-xlsx.js").then((m) => m.open(el)).catch(fail);
      return {};
    }
    // The engine finds the pattern; "no pattern" is an answer for the person, not an error for the host.
    if (op === "cmd" && arg === "data.flash-fill") {
      if (el._nxGridSel) await el._nxGridSel.settled();
      const r = await inner(op, arg);
      // A protected sheet or a PivotTable in the way is told by `xlsx-pivot.js`, as for any command.
      if (r && r.pe && !/^(pivot_|sheet_protected$)/.test(r.pe.code)) await import("./xlsx-names.js").then((m) => m.alertBox(el, "Flash Fill", r.pe.message)).catch(fail);
      return r;
    }
    if (op === "cmd" && (arg.startsWith("insert.sparkline-") || arg === "sparkline.edit-data")) {
      if (el._nxGridSel) await el._nxGridSel.settled();
      await import("./xlsx-sparklines.js").then((m) => m.open(el, arg.split("sparkline-")[1])).catch(fail);
      return {};
    }
    if (op === "cmd" && (arg === "insert.pivot-table" || arg === "data.refresh-all" || arg.startsWith("pivot."))) {
      await import("./xlsx-pivot-tools.js").then((m) => m.run(el, arg)).catch(fail);
      return {};
    }
    if (op === "cmd" && (arg === "insert.slicer" || arg.startsWith("slicer."))) {
      await import("./xlsx-slicer.js").then((m) => m.run(el, arg)).catch(fail);
      return {};
    }
    if (op === "cmd" && arg === "review.protect-sheet") {
      await import("./xlsx-protect.js").then((m) => m.open(el)).catch(fail);
      return {};
    }
    // Ctrl+T / Insert > Table (`insert.table`) and Home > Format as Table (`home.format-as-table[=TableStyleName]`).
    if (op === "cmd" && (arg === "insert.table" || arg === "home.format-as-table" || arg.startsWith("home.format-as-table="))) {
      const style = arg.includes("=") ? arg.slice(arg.indexOf("=") + 1) : undefined;
      await import("./xlsx-table-dialog.js").then((m) => m.open(el, { style })).catch(fail);
      return {};
    }
    if (op === "cmd" && arg === "table.convert-to-range") {
      await import("./xlsx-table-dialog.js").then((m) => m.convertToRange(el)).catch(fail);
      return {};
    }
    return inner(op, arg);
  };
}
