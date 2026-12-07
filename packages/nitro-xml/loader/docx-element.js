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
    // Track Changes belongs to each document: it starts from the file's own setting, unless the host set the
    // property, which then stands as an override for every document opened here.
    if (this._tcDoc !== this._d) {
      this._tcDoc = this._d;
      if (!this._tcHost) this._tc = undefined;
    }
    if (!this._readonly) (await import("./lazy/docx-caret.js")).attach(this);
    import("./lazy/docx-pages.js").then((m) => m.virtualize(this), (e) => this._emitError(e));
    await super._ao();
  }
  get trackChanges() {
    return !!this._tc;
  }
  set trackChanges(v) {
    this._tc = !!v;
    this._tcHost = true;
    this._tk();
  }
  /** The ribbon's toggle: a change to this document only, not a host override. */
  _tcToggle() {
    this._tc = !this._tc;
    this._tk();
  }
  _tcSeed(on) {
    if (this._tc === undefined) this._tc = !!on;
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
