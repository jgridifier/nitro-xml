// SPDX-License-Identifier: MIT
// Routes what the cell right-click menu's last rows send (#1248): Insert > Link (`insert.link`, Ctrl+K) opens the
// hyperlink dialog, Home > Paste Special… (`home.paste-special`, Ctrl+Alt+V) its dialog, and Alt+Down on a cell
// without a validation list opens Pick From Drop-down List. The dialogs are a separate lazy chunk.
export function attach(el) {
  if (el._nxCellMenu || el.localName !== "nitro-xlsx") return;
  el._nxCellMenu = 1;
  const inner = el.shellAction.bind(el);
  const fail = (e) => el._emitError(e);
  const dialogs = () => import("./xlsx-cell-menu-dialogs.js");
  el.shellAction = async (op, arg) => {
    if (op === "cmd" && arg === "insert.link") {
      await dialogs().then((m) => m.openLinkDialog(el)).catch(fail);
      return {};
    }
    if (op === "cmd" && arg === "home.paste-special") {
      await dialogs().then((m) => m.openPasteSpecial(el)).catch(fail);
      return {};
    }
    return inner(op, arg);
  };
  const sr = el.shadowRoot;
  const onKey = (e) => {
    if (e.key !== "ArrowDown" || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.defaultPrevented) return;
    if (el.readonly !== false || !el._d || sr.querySelector(".xg-edit, .xfb-editing")) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    void dialogs().then((m) => m.openPickList(el)).catch(fail);
  };
  // After xlsx-validation.js's own capture handler: a validated cell's arrow list wins and has already claimed the key.
  sr.addEventListener("keydown", onKey, { capture: true });
}
