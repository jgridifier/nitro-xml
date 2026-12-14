// SPDX-License-Identifier: MIT
import {
viewerOpenErrorMessage as openMsg,
isSupportedExtension as ok,
ACCEPT,
} from "./formats.js";
import {
prewarmWorker as pw,
wasmSupported as ws,
unsupportedBrowserError as ube,
} from "./bootstrap.js";
import { EventKind as EK } from "./events.js";
export function defineTag(t, C) {
if (typeof customElements === "undefined" || customElements.get(t)) return;
pw();
customElements.define(t, C);
}
const L=()=>import("./lazy/load-url.js").catch(e=>{throw Object.assign(e,{code:e.code||"load_chunk_failed"})});
export class ViewerElement extends HTMLElement {
constructor() {
super();
this._d = this._ro = this._raf = this._m = this._c = this._r = this._v = null;
}
connectedCallback() {
if (!ws()) return this._fail(ube());
this._surf();
this._bind();
const s = this.getAttribute("src");
if (s) this.loadUrl(s).catch((e) => this._emitError(e));
else this._st("empty");
}
disconnectedCallback() {
if (this._raf) cancelAnimationFrame(this._raf);
this._ro && this._ro.disconnect();
this._d && this._d.dispose();
this._d = null;
}
get document() {
return this._d;
}
async loadFile(f,n,opts){return(await L()).loadFile(this,f,n,opts);}
async loadUrl(u,opts){return(await L()).loadUrl(this,u,opts);}
async loadBuffer(b,n,opts){return(await L()).loadBuffer(this,b,n,opts);}
_ok(n) {
return !n || ok(n);
}
async _ao() {}
_css() {
return ":host{display:block;position:relative;min-height:4rem}.v{outline:none}canvas,.dom{position:absolute;inset:0;width:100%;height:100%}.msg{padding:1rem;font:14px/1.4 system-ui,sans-serif}";
}
_body() {
return '<div class="v"><canvas part="canvas"></canvas><div class="dom" part="dom"></div></div><div class="msg" hidden part="message"></div>';
}
_surf() {
if (this._c) return;
const s = this.shadowRoot || this.attachShadow({ mode: "open" });
s.innerHTML = "<style>" + this._css() + "[hidden]{display:none!important}</style>" + this._body();
this._c = s.querySelector("canvas");
this._r = s.querySelector(".dom");
this._m = s.querySelector(".msg");
this._v = s.querySelector(".v") || this;
this._s = s;
if (this._v && this._v !== this) this._v.tabIndex = 0;
}
_bx() {}
_bind() {
this._surf();
this._bx();
import("./lazy/input-bind.js").then((m) => m.bindInput(this)).catch((e) => this._emitError(e));
if (typeof ResizeObserver !== "undefined") {
this._ro = new ResizeObserver(() => this._fit());
this._ro.observe(this._v);
}
}
/** Report the surface size to the engine; `f` pushes it even when the canvas size is unchanged (a newly opened document). */
_fit(f) {
if (!this._d || this._openingPosition) return;
const d = globalThis.devicePixelRatio || 1;
const el = this._v === this ? this : this._v;
const w = el.clientWidth;
const h = el.clientHeight;
if (!w || !h) return;
const cw = Math.max(1, (w * d) | 0);
const ch = Math.max(1, (h * d) | 0);
if (!f && this._c.width === cw && this._c.height === ch) return;
this._c.width = cw;
this._c.height = ch;
this._d.pushEvent({
kind: EK.Resize,
time_ms: performance.now(),
width: w,
height: h,
dpr: d,
});
this._tick();
}
/** Box that pointer coordinates are measured from (the canvas; pptx overrides it with the slide). */
_pr() {
return this._c.getBoundingClientRect();
}
_tick() {
if (this._openingPosition) return;
if (this._raf) {
this._rd = this._rr;
return;
}
this._raf = requestAnimationFrame(async () => {
this._rr = 1;
const d = this._d;
try {
if (d) await d.tick();
} catch (e) {
if (d === this._d) this._fail(e);
} finally {
this._raf = this._rr = 0;
if (this._rd) {
this._rd = 0;
this._tick();
}
}
});
}
_show(t) {
this._surf();
this._m.hidden = !1;
this._m.textContent = t;
if (this._v !== this) this._v.style.display = "none";
else {
this._c.style.display = "none";
this._r.style.display = "none";
}
}
_st(k, e) {
this._stk = k;
if (k == "error") this._show(openMsg(e));
import("./lazy/states.js").then((m) => m.render(this, k, e)).catch((x) => this._emitError(x));
}
_clr() {
this._hl = null;
if (!this._m) return;
this._stk = 0;
this._m.hidden = !0;
this._m.textContent = "";
if (this._v !== this) this._v.style.display = "";
else {
this._c.style.display = "";
this._r.style.display = "";
}
}
_emitError(e) {
this._reportedErrors ||= new WeakSet();
if (e && typeof e === "object") {
if (this._reportedErrors.has(e)) return;
this._reportedErrors.add(e);
}
this.dispatchEvent(new CustomEvent("error", { detail: e, bubbles: true, composed: true }));
import("./lazy/load-url.js").then((m) => m.nitroError(this, e));
}
_fail(e) {
this._emitError(e);
const c = e && e.code;
if (
this._readonly !== false &&
this._d &&
!this._d._viewerReloadAttempted &&
(c === "worker_crashed" || c === "viewer_recovery_failed")
) {
void this._tryViewerReload();
return;
}
if (
this._readonly === false &&
this._d &&
!this._d._editRecoveryAttempted &&
c === "worker_crashed"
) {
void this._tryEditRecover();
return;
}
this._showViewerError(e);
}
async _tryViewerReload() {
return (await import("./lazy/recovery.js")).recoverElement.call(this, false);
}
async _tryEditRecover() {
return (await import("./lazy/recovery.js")).recoverElement.call(this, true);
}
_showViewerError(e) {
this._emitError(e);
this._st("error", e);
}
}
export class ShellViewerElement extends ViewerElement {
constructor() {
super();
this._ch = null;
this._readonly = !0;
this._wp = 1;
}
static get observedAttributes() {
return ["src", "readonly", "mode", "theme"];
}
attributeChangedCallback(n, _, v) {
if (n == "readonly") {
this._readonly = v != "false";
if (this._d) this._modeReady = (this._modeReady || Promise.resolve()).then(() => import("./lazy/host-position.js")).then(m => m.setReadonly(this)).catch(e => this._emitError(e));
}
if (n == "theme") this._tm(v);
if (n == "mode") {
if (v == "embedded") import("./lazy/preload.js").then((m) => m.preload()).catch(() => {/*best-effort: open reports*/});
if (this._ch) this._em();
}
}
get mode() {
return this.getAttribute("mode") || "full";
}
set mode(v) {
this.setAttribute("mode", v);
}
get theme() {
return this._th;
}
set theme(v) {
this._tm(v);
}
_tm(v) {
this._th = v;
import("./lazy/theme.js").then((m) => m.applyTheme(this, v));
}
async _em() {
const e = this.mode;
if (e != "full" || this._emb) (await import("./lazy/embedded/index.js")).setMode(this, e);
}
connectedCallback() {
this._readonly = this.getAttribute("readonly") != "false";
super.connectedCallback();
}
get readonly() {
return this._readonly;
}
set readonly(v) { this.setAttribute("readonly", String(!!v)); }
getPosition() {
return { ...this._d?._position, scrollTop: this.localName === "nitro-xlsx" ? this._d?._position?.scrollTop || 0 : this._r?.scrollTop || 0, scrollLeft: this.localName === "nitro-xlsx" ? this._d?._position?.scrollLeft || 0 : this._r?.scrollLeft || 0 };
}
async setPosition(pos) { return (await import("./lazy/host-position.js")).setPosition(this, pos); }
async reload(bytes, opts) { return (await import("./lazy/host-position.js")).reload(this, bytes, opts); }
getHighlights(){return(this._hl||[]).map(h=>({...h}))}
async _ao() {
await this._boundShell;
if (this._d && this._ch) this._d._chromeEl = this._ch;
await this.shellAction("ui", this._frameChrome || this.mode == "embedded" ? "f" : "");
const z=this.getAttribute("zoom");if(z)await this.shellAction("zoom-set",z);
await this._em();
await (await import("./lazy/ha.js")).attach(this);
}
_css() {
return ":host{display:flex;flex-direction:column;min-height:12rem;background:#fff}.v{position:relative;flex:1;min-height:0;outline:none;background:#fff}canvas,.dom{position:absolute;inset:0;width:100%;height:100%}canvas{background:#fff}.msg{padding:1rem;font:14px/1.4 system-ui,sans-serif}:host([mode=view]) .v{order:-1;margin-top:40px;}";
}
_body() {
return '<div class="chrome"></div><div class="v"><canvas part="canvas"></canvas><div class="dom" part="dom"></div></div><div class="msg" hidden part="message"></div>';
}
_surf() {
super._surf();
this._ch = this._s.querySelector(".chrome");
}
_bx() {
this._boundShell = import("./lazy/shell-bind.js").then(m => m.bindShell.call(this));
}
async _downloadBytes(bytes, name) {
return (await import("./lazy/download.js")).downloadBytes.call(this, bytes, name);
}
async save() {
try {
if (this._readonly) throw new Error("read-only");
if (!this._d?.save) throw new Error("no document");
return await this._d.save();
} catch (e) { this._fail(e); throw e; }
}
async saveAs() {
return (await import("./lazy/download.js")).saveAs(this);
}
get versionTag(){return this._versionTag??null}
get conflictPrefer(){return this.getAttribute("conflict-prefer")=="mine"?"mine":"theirs"}
set conflictPrefer(v){this.setAttribute("conflict-prefer",v=="mine"?"mine":"theirs")}
async download(name) {
return (await import("./lazy/download.js")).download(this, name);
}
async shellAction(op, arg = "") {
if (!this._d) return null;
const r = await this._d.shellAction(op, arg);
(r.h!=null||r.hf!=null)&&this._ch&&(await import("./lazy/chrome-patch.js")).applyChromePatch(this._ch,r);
if (r.save || r.c != null || r.p) await (await import("./lazy/shell-result.js")).settle(this, r);
r.ui&&r.ui.find&&!op.indexOf("find")&&this.dispatchEvent(new CustomEvent("nitro-find",{detail:r.ui.find,bubbles:!0}));
this._tick();
return r;
}
}
for(const n of"setHighlights addHighlights removeHighlight clearHighlights revealHighlight registerCommand registerContextItem registerPane openPane closePane configureCommands executeCommand queryCommandState print exportPdf whenPrintReady".split(" "))ShellViewerElement.prototype[n]=function(...a){return import("./lazy/ext.js").then(m=>m[n](this,...a))};
for(const n of["saveVersion","mergeRemote"])ShellViewerElement.prototype[n]=function(...a){return import("./lazy/cosave.js").then(m=>m[n](this,...a))};
ShellViewerElement.prototype.extensionApiVersion=1;
export function defineNitroXml() {
defineTag("nitro-xml", NitroXmlElement);
}
export class NitroXmlElement extends ViewerElement {
static get observedAttributes() {
return ["src", "accept"];
}
get accept() {
return this.getAttribute("accept") || ACCEPT;
}
}
