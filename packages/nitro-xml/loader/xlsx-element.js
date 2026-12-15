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
  // Push the surface size even into an unchanged canvas (loadBuffer on a live element).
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
    // Reserve the formula bar from the first paint, so the grid does not jump when the chrome mounts.
    return super._css() + ".chrome{min-height:29px;box-sizing:border-box}:host([mode=view]) .chrome{min-height:0}";
  }
}
