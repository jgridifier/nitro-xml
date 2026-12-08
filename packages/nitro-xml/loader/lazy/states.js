// SPDX-License-Identifier: MIT
// Empty, loading and error states for the viewer elements (#769). Loaded on demand by
// element.js `_st`; colours come only from `--nx-*` tokens (system colours when no theme is set).
import { ACCEPT } from "../formats.js";

const LAYOUT = { "nitro-xlsx": "grid", "nitro-pptx": "slide" };
const NOUN = { grid: "a spreadsheet", slide: "a presentation", page: "a document" };
const ACC = {
  "nitro-xlsx": ".xlsx,.xlsm,.xltx,.xltm",
  "nitro-docx": ".docx,.docm,.dotx,.dotm",
  "nitro-pptx": ".pptx,.pptm,.potx,.potm",
};
/** Retrying cannot fix these; the card omits the button. */
const FINAL = ["unsupported_browser", "unsupported_format", "input_too_large", "compression_ratio", "total_too_large", "part_too_large", "too_many_parts", "duplicate_part", "unsafe_part_name", "encrypted_entry", "overlapping_entries"];

const CSS = `:host{position:relative}
.msg{box-sizing:border-box;padding:0;color:var(--nx-ink,CanvasText);font-family:var(--nx-font-sans,system-ui,sans-serif)}
.msg:not([hidden]){flex:1;min-height:12rem;display:flex}
.msg.ov{position:absolute;inset:0;z-index:5;background:var(--nx-bg,Canvas)}
.nx{flex:1;display:flex;align-items:center;justify-content:center;padding:calc(var(--nx-space,8px)*3);min-width:0}
.nx[data-state=empty]{margin:calc(var(--nx-space,8px)*2);border:2px dashed var(--nx-border,ButtonBorder);border-radius:var(--nx-radius,4px);background:var(--nx-bg-subtle,ButtonFace)}
.nx[data-state=empty][data-over]{border-color:var(--nx-accent,var(--acc,Highlight))}
.nx[data-state=error]{background:var(--nx-bg,Canvas)}
.cd{max-width:30rem;text-align:center;display:flex;flex-direction:column;gap:var(--nx-space,8px);align-items:center}
.cd h2{margin:0;font-size:16px;font-weight:600}
.cd p{margin:0;font-size:13px;line-height:1.45;color:var(--nx-ink-muted,GrayText);overflow-wrap:anywhere}
.cd code{font:12px ui-monospace,SFMono-Regular,Menlo,monospace;padding:2px calc(var(--nx-space,8px)*.75);border:1px solid var(--nx-border,ButtonBorder);border-radius:var(--nx-radius,4px);background:var(--nx-bg-subtle,ButtonFace);color:var(--nx-ink,CanvasText)}
.ic{width:36px;height:36px;border-radius:50%;border:2px solid var(--nx-accent,var(--acc,Highlight));color:var(--nx-accent,var(--acc,Highlight));display:flex;align-items:center;justify-content:center;font:700 18px/1 var(--nx-font-sans,system-ui,sans-serif)}
.bt{font:inherit;font-size:13px;padding:6px calc(var(--nx-space,8px)*2);border-radius:var(--nx-radius,4px);border:1px solid var(--nx-border,ButtonBorder);background:var(--nx-bg,Canvas);color:var(--nx-ink,CanvasText);cursor:pointer}
.bt.pri{background:var(--nx-accent,var(--acc,Highlight));border-color:var(--nx-accent,var(--acc,Highlight));color:var(--nx-accent-contrast,HighlightText)}
.bt:focus-visible{outline:2px solid var(--nx-accent,var(--acc,Highlight));outline-offset:2px}
.sk{flex:1;display:flex;flex-direction:column;min-width:0;position:relative;overflow:hidden}
.sk i{display:block;border-radius:2px;background:var(--nx-border,ButtonBorder);opacity:.55}
.sk .pg{position:absolute;left:0;top:0;height:3px;width:100%;transform-origin:0 0;background:var(--nx-accent,var(--acc,Highlight));animation:nxi 1.4s ease-in-out infinite}
.sk .pg[data-p]{animation:none;transform:scaleX(var(--p,0))}
.sk .lb{position:absolute;right:calc(var(--nx-space,8px)*2);bottom:calc(var(--nx-space,8px)*1.5);font-size:12px;color:var(--nx-ink-muted,GrayText)}
.sk[data-layout=grid]{background:var(--nx-bg,Canvas)}
.sk .gh{display:flex;gap:1px;height:22px;background:var(--nx-bg-subtle,ButtonFace);border-bottom:1px solid var(--nx-border,ButtonBorder);padding-left:40px}
.sk .gh i{flex:0 0 88px;height:10px;align-self:center;margin:0 calc(var(--nx-space,8px)*1.5)}
.sk .gb{flex:1;display:grid;grid-template-columns:40px 1fr;min-height:0}
.sk .gr{background:var(--nx-bg-subtle,ButtonFace);border-right:1px solid var(--nx-border,ButtonBorder);display:flex;flex-direction:column;gap:11px;padding:7px 12px}
.sk .gr i{height:8px}
.sk .gc{background-image:linear-gradient(var(--nx-border,ButtonBorder) 1px,transparent 1px),linear-gradient(90deg,var(--nx-border,ButtonBorder) 1px,transparent 1px);background-size:100% 26px,89px 100%;opacity:.3}
.sk[data-layout=page]{background:var(--nx-bg-subtle,ButtonFace);align-items:center;padding:calc(var(--nx-space,8px)*3) 0}
.sk .pp{width:min(612px,86%);flex:1;background:var(--nx-bg,Canvas);border:1px solid var(--nx-border,ButtonBorder);padding:48px 56px;display:flex;flex-direction:column;gap:12px}
.sk .pp i{height:9px}
.sk .pp i.h{height:18px;width:45%;margin-bottom:10px}
.sk[data-layout=slide]{flex-direction:row;background:var(--nx-bg-subtle,ButtonFace)}
.sk .th{flex:0 0 clamp(96px,14%,168px);border-right:1px solid var(--nx-border,ButtonBorder);padding:calc(var(--nx-space,8px)*1.5);display:flex;flex-direction:column;gap:calc(var(--nx-space,8px)*1.5);background:var(--nx-bg,Canvas)}
.sk .th b{display:block;aspect-ratio:16/9;border:1px solid var(--nx-border,ButtonBorder);background:var(--nx-bg-subtle,ButtonFace)}
.sk .sl{flex:1;display:flex;align-items:center;justify-content:center;min-width:0;padding:calc(var(--nx-space,8px)*3)}
.sk .sd{width:min(100%,calc((100cqh - 48px)*16/9));max-height:100%;aspect-ratio:16/9;background:var(--nx-bg,Canvas);border:1px solid var(--nx-border,ButtonBorder);padding:7% 8%;box-sizing:border-box;display:flex;flex-direction:column;gap:5%}
.sk .sd i{height:7%}
.sk .sd i.h{height:12%;width:60%}
.msg.ov{container-type:size}
@keyframes nxi{0%{transform:translateX(-100%) scaleX(.4)}100%{transform:translateX(100%) scaleX(.4)}}
@media (prefers-reduced-motion:reduce){.sk .pg{animation:none;transform:scaleX(.4)}}`;

const w = (n) => `<i style="width:${n}%"></i>`;
const bars = (...ns) => ns.map(w).join("");
const SKELETON = {
  grid: `<div class="gh">${"<i></i>".repeat(14)}</div><div class="gb"><div class="gr">${"<i></i>".repeat(24)}</div><div class="gc"></div></div>`,
  page: `<div class="pp"><i class="h"></i>${bars(100, 96, 99, 88, 100, 94, 60, 100, 97, 91, 100, 70)}</div>`,
  slide: `<div class="th">${"<b></b>".repeat(5)}</div><div class="sl"><div class="sd"><i class="h"></i>${bars(90, 80, 85, 60)}</div></div>`,
};

function el_(tag, attrs, text) {
  const e = document.createElement(tag);
  for (const k in attrs) e.setAttribute(k, attrs[k]);
  if (text != null) e.textContent = text;
  return e;
}

export function render(host, kind, err) {
  // The load may have finished (or another state taken over) while this chunk was loading.
  if (host._stk !== kind) return;
  // mode="view" has its own calm states (lazy/view/states.js).
  if (host.mode === "view") return void import("./view/states.js").then((m) => m.render(host, kind, err)).catch((e) => host._emitError(e));
  host._surf();
  host._m.hidden = false;
  const s = host._s;
  if (!s.querySelector("style[data-nx-states]")) {
    const st = el_("style", { "data-nx-states": "" }, CSS);
    s.prepend(st);
  }
  const layout = LAYOUT[host.localName] || "page";
  const m = host._m;
  m.className = kind == "loading" ? "msg ov" : "msg";
  m.replaceChildren();
  host._pg = null;
  if (kind == "loading") {
    const sk = el_("div", { class: "sk", role: "status", "aria-label": "Opening file", "data-state": "loading", "data-layout": layout });
    sk.innerHTML = SKELETON[layout];
    const pg = el_("div", { class: "pg" });
    const lb = el_("div", { class: "lb", "aria-hidden": "true" }, "Opening…");
    sk.append(pg, lb);
    host._pg = (loaded, total) => {
      if (!(total > 0)) return;
      const p = Math.min(1, loaded / total);
      pg.dataset.p = "";
      pg.style.setProperty("--p", String(p));
      lb.textContent = `Opening… ${Math.round(p * 100)}%`;
    };
    m.append(sk);
    return;
  }
  const box = el_("div", { class: "nx", "data-state": kind, "data-layout": layout });
  const cd = el_("div", { class: "cd" });
  if (kind == "error") {
    box.setAttribute("role", "alert");
    const code = (err && err.code) || "unknown_error";
    cd.append(
      el_("div", { class: "ic", "aria-hidden": "true" }, "!"),
      el_("h2", {}, "Couldn't open this file"),
      el_("p", {}, (err && err.message) || String(err)),
    );
    if (err && err.limit != null) {
      const n = (v) => Number(v).toLocaleString();
      cd.append(el_("p", {}, `${err.part ? err.part + ": " : ""}${err.actual != null ? n(err.actual) + " found, " : ""}limit ${n(err.limit)}. The page that embeds this viewer can raise the limit.`));
    }
    const c = el_("p");
    c.append("Error code ", el_("code", { "data-nx-code": "" }, code));
    cd.append(c);
    if (host._rt && !FINAL.includes(code)) {
      const b = el_("button", { type: "button", class: "bt pri", "data-nx-retry": "" }, "Try again");
      // A failed retry already went through the element's error path (_fail); _emitError ignores an error it has reported.
      b.onclick = () => host._rt().catch((e) => host._emitError(e));
      cd.append(b);
    }
  } else {
    const accept = ACC[host.localName] || ACCEPT;
    const input = el_("input", { type: "file", accept, hidden: "" });
    const b = el_("button", { type: "button", class: "bt pri", "data-nx-browse": "" }, "Browse files");
    // loadFile already reported a failure through _fail; _emitError ignores an error it has reported.
    const open = (f) => f && host.loadFile(f).catch((e) => host._emitError(e));
    b.onclick = () => input.click();
    input.onchange = () => open(input.files[0]);
    box.ondragover = (e) => { e.preventDefault(); box.dataset.over = ""; };
    box.ondragleave = () => delete box.dataset.over;
    box.ondrop = (e) => { e.preventDefault(); delete box.dataset.over; open(e.dataTransfer.files[0]); };
    cd.append(
      el_("div", { class: "ic", "aria-hidden": "true" }, "+"),
      el_("h2", {}, `Drop ${NOUN[layout]} here`),
      el_("p", {}, "or choose a file. It opens in your browser and is never uploaded."),
      b,
      input,
    );
  }
  box.append(cd);
  m.append(box);
}
