// SPDX-License-Identifier: MIT
import { defineTag, ShellViewerElement } from "./element.js";
const P = /\.(docx|docm|dotx|dotm)$/i;
export function defineNitroDocx() {
  defineTag("nitro-docx", NitroDocxElement);
}
export class NitroDocxElement extends ShellViewerElement {
  _ok(n) {
    return !!n && P.test(n);
  }
  async _ao() {
    if (this._tcDoc !== (this._tcDoc = this._d) && !this._tcHost) this._tc = void 0;
    if (!this._readonly) (await import("./lazy/docx-caret.js")).attach(this);
    import("./lazy/docx-pages.js").then((m) => m.virtualize(this), (e) => this._emitError(e));
    await super._ao();
  }
  get trackChanges() {
    return !!this._tc;
  }
  set trackChanges(v) {
    this._tcHost = 1;
    this._tcToggle(!!v);
  }
  _tcToggle(v = !this._tc, quiet) {
    this._tc = v;
    quiet || this._tk();
  }
  get reviewAuthor() {
    return this._ra || "Author";
  }
  set reviewAuthor(v) {
    this._ra = "" + (v ?? "");
    this._tk();
  }
  _tk() {
    import("./lazy/docx-track.js").then((m) => m.apply(this), (e) => this._emitError(e));
  }
  _css() {
    return super._css() + ".dom{overflow:auto}";
  }
}
