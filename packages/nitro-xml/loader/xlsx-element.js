// SPDX-License-Identifier: MIT
import { defineTag, ShellViewerElement } from "./element.js";
const X = /\.(xlsx|xlsm|xltx|xltm)$/i;
export function defineNitroXlsx() {
  defineTag("nitro-xlsx", NitroXlsxElement);
}
export class NitroXlsxElement extends ShellViewerElement {
  _ok(n) {
    return !!n && X.test(n);
  }
  // A workbook opened into an unchanged canvas (loadBuffer on a live element) must still get the surface size:
  // the old chrome reflow used to trigger the ResizeObserver by accident, and reserving the formula bar removes it.
  get _rzo() {
    return true;
  }
  async _ao() {
    await super._ao();
    (await import("./lazy/xlsx-grid-style.js")).adoptGridStyle(this);
  }
  getNames() {
    return import("./lazy/xlsx-names.js").then((m) => m.names(this));
  }
  goTo(t) {
    return import("./lazy/xlsx-names.js").then((m) => m.goTo(this, t));
  }
  recentGoTo() {
    return import("./lazy/xlsx-names.js").then((m) => m.recentGoTo(this));
  }
  goToSpecial(spec) {
    return import("./lazy/xlsx-special.js").then((m) => m.goToSpecial(this, spec));
  }
  _css() {
    // Reserve the formula bar from the first paint. The chrome mounts in two stages (a zero-height hotkey
    // wrapper, then the ribbon and formula bar), so `:empty` stopped matching before the grid painted and
    // the grid jumped down by the formula bar's height. View mode shows no formula bar, so no gap there.
    return super._css() + ".chrome{min-height:29px;box-sizing:border-box}:host([mode=view]) .chrome{min-height:0}";
  }
}
