// SPDX-License-Identifier: MIT
import { defineTag, ShellViewerElement } from "./element.js";
const P = /\.(pptx|pptm|potx|potm)$/i;
export function defineNitroPptx() {
  defineTag("nitro-pptx", NitroPptxElement);
}
export class NitroPptxElement extends ShellViewerElement {
  _ok(n) {
    return !!n && P.test(n);
  }
  async _ao() {
    if (!this._readonly) (await import("./lazy/pptx-caret.js")).attach(this);
    await super._ao();
    (await import("./lazy/pptx-slideshow.js")).attach(this);
  }
  async startSlideShow(o) {
    return (await import("./lazy/pptx-slideshow.js")).start(this, o);
  }
  async endSlideShow() {
    return (await import("./lazy/pptx-slideshow.js")).end(this);
  }
}
