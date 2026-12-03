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
    if (!this._readonly) {
      (await import("./lazy/docx-caret.js")).attach(this);
      // A host may set trackChanges / reviewAuthor before the document is ready.
      this.addEventListener("nitro-parse-complete", () => (this._tc || this._ra) && this._tcApply());
    }
    await super._ao();
  }
  /** Track Changes (#628): typing and deleting write `w:ins` / `w:del` for `reviewAuthor`. */
  get trackChanges() {
    return !!this._tc;
  }
  set trackChanges(v) {
    this._tc = !!v;
    this._tcApply();
  }
  /** Name written on tracked changes (default "Author"). */
  get reviewAuthor() {
    return this._ra || "Author";
  }
  set reviewAuthor(v) {
    this._ra = String(v || "");
    this._tcApply();
  }
  _tcApply() {
    const run = async () => {
      if (this._readonly || !this.shellAction) return;
      await this.shellAction("cmd", "review.author=" + this.reviewAuthor);
      await this.shellAction("cmd", this._tc ? "review.track-on" : "review.track-off");
      this.dispatchEvent(new CustomEvent("nitro-track-changes", { detail: { on: !!this._tc, author: this.reviewAuthor }, bubbles: true }));
    };
    const d = this._d;
    if (!d) return void (this._tcPending = true);
    (d.whenEditReady ? d.whenEditReady() : Promise.resolve()).then(run).catch((e) => this._emitError && this._emitError(e));
  }
  _css() {
    return super._css() + ".dom{overflow:auto}";
  }
}
