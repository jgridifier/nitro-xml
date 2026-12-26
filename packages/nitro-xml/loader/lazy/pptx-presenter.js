// SPDX-License-Identifier: MIT
/**
 * Presenter View, show side. Opens a second window (about:blank, same origin) whose page script is
 * `pptx-presenter-view.js`, and talks to it only through postMessage (state out, commands in). When the
 * browser blocks the popup, or the host asks for it (`presenter: "inline"`, Alt+F5: PowerPoint's
 * monitor-less debug mode), the same view is mounted in-page over the show with direct calls.
 *
 * The audience window stays in sync both ways: every show change (key, click, auto-advance, a build)
 * calls `update()`, and every presenter command goes through the show's own navigation.
 */
import { createThumbs } from "./ribbon/thumbs.js";
import { mountView } from "./pptx-presenter-view.js";
import { appendWhole } from "./frame-scope.js";

/** A transferable snapshot of a rendered slide; the view scales it, so the renderer's own fit transform goes. */
function snapOf(r) {
  if (!r) return null;
  const c = r.clone.cloneNode(true);
  c.style.transform = "none";
  return { html: c.outerHTML, css: r.css.map((s) => s.textContent).join("\n"), w: r.w, h: r.h };
}

/**
 * @param {HTMLElement} el the `<nitro-pptx>`
 * @param {{live():boolean,at():number,count():number,read(i:number):Promise<{notes:string}>,blank():string|null,builds():{index:number,count:number}|null,cmd(name:string,n?:number):void}} ctl
 * @param {{mode?:"popup"|"inline"}} [opts]
 * @returns {{mode:"popup"|"inline", reason:string|null, update(light?:boolean):void, close():void}}
 */
export function openPresenter(el, ctl, opts = {}) {
  const origin = location.origin;
  let win = null;
  let reason = null;
  if (opts.mode !== "inline") {
    try {
      win = window.open("", "nitro-presenter", "popup=yes,width=1180,height=720");
    } catch (x) {
      reason = `window.open failed: ${x && x.message}`;
    }
    if (!win || win.closed) {
      win = null;
      reason = reason || "popup blocked";
    }
  }
  const thumbs = createThumbs();
  let started = null;
  let gen = 0;
  let view = null;
  let closed = false;
  let post;
  let inlineRoot = null;

  const onMsg = (e) => {
    if (!win || e.source !== win || e.origin !== origin) return;
    const m = e.data;
    if (m.t === "ready") update();
    else if (m.t === "cmd") command(m);
    else if (m.t === "closed") close(true);
  };
  const command = (m) => ctl.cmd(m.cmd, m.n);

  if (win) {
    window.addEventListener("message", onMsg);
    post = (m) => win.postMessage(m, origin);
    win.document.title = "Presenter View";
    win.document.documentElement.style.cssText = "height:100%";
    win.document.body.style.cssText = "margin:0;height:100%;background:#1b1b1b";
    win.__nxPresenter = { origin };
    const s = win.document.createElement("script");
    s.type = "module";
    s.src = new URL("./pptx-presenter-view.js", import.meta.url).href;
    win.document.head.append(s);
  } else {
    inlineRoot = document.createElement("div");
    inlineRoot.setAttribute("data-nitro-presenter", "");
    inlineRoot.style.cssText = "position:absolute;inset:0;z-index:2147483001";
    appendWhole(el.shadowRoot, inlineRoot);
    view = mountView(inlineRoot, command, { keyTarget: false });
    post = (m) => view.recv(m);
  }

  /** The deck's bytes feed a hidden renderer for the next-slide preview (started once, on first use). */
  async function ready() {
    if (!started) {
      started = el.save().then((bytes) => thumbs.start(bytes, "presenter.pptx", ctl.count()));
    }
    await started;
  }

  async function refresh(g, light) {
    // The show is still starting (its first slide is not painted yet): `update()` runs again when it is.
    if (!ctl.live()) return;
    const at = ctl.at();
    const count = ctl.count();
    const model = await ctl.read(at);
    if (g !== gen || closed) return;
    // `light`: the slide was just changed and is not painted yet. Counter, notes and blank state follow at once;
    // the pictures wait for the paint (a capture now would file the old slide under the new number).
    const live = light ? null : thumbs.capture(el, at);
    const base = { t: "state", at, count, notes: model.notes || "", blank: ctl.blank(), step: ctl.builds() };
    post({ ...base, cur: light ? undefined : live ? snapOf(live) : null, next: at + 1 < count ? undefined : "end" });
    if (light || at + 1 >= count) return;
    try {
      await ready();
      const nxt = await thumbs.render(at + 1);
      if (g !== gen || closed) return;
      post({ ...base, next: snapOf(nxt), ...(live ? {} : { cur: snapOf(await thumbs.render(at)) }) });
    } catch (x) {
      el._emitError(x);
      if (g === gen && !closed) post({ ...base, error: `Next slide preview unavailable: ${x && x.message}` });
    }
  }

  function update(light = false) {
    if (closed) return;
    const g = ++gen;
    refresh(g, light).catch((x) => el._emitError(x));
  }

  function close(fromWindow = false) {
    if (closed) return;
    closed = true;
    gen++;
    window.removeEventListener("message", onMsg);
    if (view) view.dispose();
    if (inlineRoot) inlineRoot.remove();
    if (win && !fromWindow && !win.closed) win.close();
    thumbs.stop();
  }

  // The popup reports `ready`; inline has nothing to wait for.
  if (!win) update();
  return { mode: win ? "popup" : "inline", reason, update, close, get window() { return win; } };
}
