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
  // The fit and the centring need the surface size from the first frame: `_fit` is forced after open
  // (see lazy/load-url.js) because a deck opened into an unchanged canvas would get no resize.
  get _rzo() {
    return true;
  }
  // The slide sits centred in a scrolling desk, so pointer x/y are taken from the slide box, not the viewport.
  _pr() {
    const s = this.shadowRoot.querySelector("[aria-roledescription=slide]");
    return (s || this._c).getBoundingClientRect();
  }
  _css() {
    return super._css() + ".dom{display:flex;overflow:auto}.v{background:var(--nx-canvas,#e6e6e6)}canvas{background:transparent}";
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
