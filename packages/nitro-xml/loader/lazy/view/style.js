// SPDX-License-Identifier: MIT
// View-mode skin. Every colour is a --nx-view-* token that falls back to the shared --nx-* token, then to a
// neutral grey (light, or dark under prefers-color-scheme / the dark theme). Motion is opacity only, <=150ms.
export const CSS = `
:host([mode=view]){position:relative;--vwl-bg:#fff;--vwl-ink:#1f2328;--vwl-muted:#656d76;--vwl-line:#d8dce2;--vwl-s2:#f1f3f5;--vwl-desk:#eceef1;--vwl-skel:#e4e7eb;--vwl-acc:#2563eb}
@media (prefers-color-scheme:dark){:host([mode=view]:not([data-theme])){--vwl-bg:#16181b;--vwl-ink:#e6e8eb;--vwl-muted:#9aa1ab;--vwl-line:#2b2f35;--vwl-s2:#23272c;--vwl-desk:#0e1012;--vwl-skel:#23272c;--vwl-acc:#6ea8fe}}
:host([mode=view][data-theme=dark]){--vwl-bg:#16181b;--vwl-ink:#e6e8eb;--vwl-muted:#9aa1ab;--vwl-line:#2b2f35;--vwl-s2:#23272c;--vwl-desk:#0e1012;--vwl-skel:#23272c;--vwl-acc:#6ea8fe}
:host([mode=view]){--vw-bg:var(--nx-view-bar-bg,var(--nx-bg,var(--vwl-bg)));--vw-ink:var(--nx-view-fg,var(--nx-view-ink,var(--nx-ink,var(--vwl-ink))));--vw-muted:var(--nx-view-muted,var(--nx-ink-muted,var(--vwl-muted)));--vw-line:var(--nx-view-border,var(--nx-view-line,var(--nx-border,var(--vwl-line))));--vw-s2:var(--nx-view-surface-2,var(--nx-bg-subtle,var(--vwl-s2)));--vw-desk:var(--nx-view-desk,var(--nx-canvas,var(--vwl-desk)));--vw-skel:var(--nx-view-skeleton,var(--vwl-skel));--vw-acc:var(--nx-view-accent,var(--nx-accent,var(--vwl-acc)))}
:host([mode=view]){--vw-h:clamp(32px,var(--nx-view-bar-height,40px),48px);--vw-r:var(--nx-view-radius,6px);display:flex;flex-direction:column;width:100%;height:100%;min-width:0;overflow:hidden}
:host([mode=view][view-density=compact]){--vw-h:clamp(32px,var(--nx-view-bar-height,32px),48px)}
:host([mode=view]) .chrome{display:none}
:host([mode=view]) .v{margin-top:var(--vw-h)!important}
:host([mode=view][data-vw-ol]:not([data-vw-sheet])) .v{margin-left:240px}
::highlight(nx-find){background-color:color-mix(in srgb,var(--vw-acc) 26%,transparent);color:inherit}
::highlight(nx-find-cur){background-color:color-mix(in srgb,var(--vw-acc) 62%,transparent);color:inherit}
[data-nx-find]{outline:2px solid var(--vw-acc);outline-offset:3px;border-radius:2px}
:host([mode=view][data-slideshow]) .vw,:host([mode=view][data-slideshow]) .vw-foot,:host([mode=view][data-slideshow]) .vw-rail{display:none!important}
:host([mode=view][data-slideshow]) .v{margin-top:0!important}
:host([mode=view][data-nx-view=docx]) .v,:host([mode=view][data-nx-view=docx]) canvas,:host([mode=view][data-nx-view=pptx]) .v{background:var(--vw-desk)}
:host([mode=view][data-nx-view=pptx]) canvas{visibility:hidden}
:host([mode=view][data-nx-view=docx]) .dve-print-pages{gap:calc(24px / var(--dve-zoom,1));padding:calc(24px / var(--dve-zoom,1)) 0}
:host([mode=view][data-nx-view=docx]) .dve-print-page{box-shadow:0 0 0 1px var(--vw-line),0 1px 4px color-mix(in srgb,var(--vw-ink) 8%,transparent)}
.vw{position:absolute;z-index:4;top:0;left:0;right:0;box-sizing:border-box;height:var(--vw-h);display:grid;grid-template-columns:minmax(0,1fr) auto minmax(0,1fr);align-items:center;gap:8px;padding:0 8px;background:var(--vw-bg);color:var(--vw-ink);border-bottom:1px solid var(--vw-line);font-size:13px;line-height:1.2;font-family:var(--nx-view-font,inherit);container:vw/inline-size;transition:opacity .15s}
.vw[hidden],.vw [hidden]{display:none!important}
.vw-l,.vw-c,.vw-r{display:flex;align-items:center;min-width:0;gap:2px}
.vw-l{justify-self:start;max-width:100%}
.vw-c{justify-self:center;gap:4px}
.vw-r{justify-self:end}
.vw-name{flex:0 1 auto;min-width:0;padding:0 6px;font-weight:500;color:var(--vw-muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;border-radius:4px;line-height:32px}
.vw-b{all:unset;box-sizing:border-box;position:relative;display:inline-flex;flex:none;align-items:center;justify-content:center;min-width:32px;height:32px;padding:0 6px;border-radius:var(--vw-r);color:var(--vw-ink);cursor:pointer;font:inherit;font-size:13px}
.vw-b:hover:not(:disabled),.vw-b[aria-expanded=true],.vw-b[aria-pressed=true]{background:var(--vw-s2)}
.vw-b:disabled{opacity:.4;cursor:default}
.vw-b svg{fill:none;stroke:currentColor;stroke-width:1.5;stroke-linecap:round;stroke-linejoin:round}
.vw-b svg [fill=currentColor]{stroke:none}
.vw :focus-visible,.vw-foot :focus-visible,.vw-rail :focus-visible,.vw-ol :focus-visible,.vw-msg :focus-visible{outline:2px solid var(--vw-acc);outline-offset:-2px}
.vw :focus:not(:focus-visible){outline:none}
.vw-fit{font-weight:500;padding:0 8px}
.vw-pos{min-width:5.5em;text-align:center;color:var(--vw-muted);font-variant-numeric:tabular-nums;white-space:nowrap}
.vw-pos:empty{display:none}
.vw-seg{display:flex;gap:2px;padding:1px;background:var(--vw-s2);border-radius:calc(var(--vw-r) + 2px);max-width:100%;overflow:hidden}
.vw-seg button{all:unset;box-sizing:border-box;padding:0 10px;height:32px;line-height:32px;border-radius:var(--vw-r);color:var(--vw-muted);cursor:pointer;white-space:nowrap;font:inherit;font-size:13px}
.vw-seg button[aria-selected=true]{background:var(--vw-bg);color:var(--vw-ink);font-weight:500;box-shadow:0 0 0 1px var(--vw-line),inset 0 -2px 0 var(--vw-acc)}
.vw-sel{box-sizing:border-box;height:28px;max-width:11em;padding:0 6px;border:1px solid var(--vw-line);border-radius:var(--vw-r);background:var(--vw-bg);color:var(--vw-ink);font:inherit;font-size:13px}
.vw-seg[hidden],.vw-sel[hidden]{display:none}
.vw-zoom{display:contents}
.vw[data-err] :is(.vw-c,.vw-zoom,.vw-find,.vw-rb){display:none}
.vw-q::-webkit-search-cancel-button{display:none}
.vw-find{display:flex;align-items:center;gap:2px}
.vw-q{box-sizing:border-box;width:14em;height:28px;padding:0 5.5em 0 8px;border:1px solid var(--vw-line);border-radius:var(--vw-r);background:var(--vw-bg);color:var(--vw-ink);font:inherit;font-size:13px}
.vw-q::placeholder{color:var(--vw-muted)}
.vw-qw{position:relative;display:flex;align-items:center}
.vw-qw[hidden]{display:none}
.vw-fs{position:absolute;right:8px;color:var(--vw-muted);font-size:12px;font-variant-numeric:tabular-nums;pointer-events:none}
.vw-qw[data-none] .vw-q{border-color:color-mix(in srgb,var(--vw-muted) 70%,transparent)}
.vw-fn{display:flex}
.vw-more{position:relative;display:flex}
.vw-menu{position:absolute;z-index:6;right:0;top:calc(100% + 4px);min-width:11em;padding:4px;display:flex;flex-direction:column;background:var(--vw-bg);border:1px solid var(--vw-line);border-radius:calc(var(--vw-r) + 2px);box-shadow:0 4px 16px color-mix(in srgb,var(--vw-ink) 12%,transparent);opacity:0;visibility:hidden;transition:opacity .12s}
.vw-menu[data-open]{opacity:1;visibility:visible}
.vw-menu button{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:8px;min-height:32px;padding:0 10px;border-radius:var(--vw-r);color:var(--vw-ink);cursor:pointer;white-space:nowrap;font:inherit;font-size:13px}
.vw-menu button:hover,.vw-menu button:focus-visible{background:var(--vw-s2)}
.vw-menu svg{fill:none;stroke:currentColor;stroke-width:1.5;stroke-linecap:round;stroke-linejoin:round}
.vw-mz{display:none!important}
.vw-sep{height:1px;margin:4px 2px;background:var(--vw-line)}
.vw-foot{flex:none;box-sizing:border-box;height:24px;padding:0 12px;display:flex;align-items:center;background:var(--vw-bg);color:var(--vw-muted);border-top:1px solid var(--vw-line);font-size:12px;line-height:1;font-family:var(--nx-view-font,inherit);font-variant-numeric:tabular-nums;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.vw-foot[hidden]{display:none}
.vw-rail{position:absolute;z-index:3;left:0;top:var(--vw-h);bottom:0;width:176px;box-sizing:border-box;padding:8px;overflow:auto;display:flex;flex-direction:column;gap:8px;background:var(--vw-bg);border-right:1px solid var(--vw-line);opacity:0;visibility:hidden;transition:opacity .15s}
.vw-rail[data-open]{opacity:1;visibility:visible}
.vw-rail button{all:unset;box-sizing:border-box;display:flex;gap:6px;align-items:flex-start;padding:4px;border-radius:6px;cursor:pointer;color:var(--vw-muted);font-size:12px}
.vw-rail button:hover{background:var(--vw-s2)}
.vw-rail .vw-thb{position:relative;flex:1;min-width:0;aspect-ratio:var(--nx-slide-shape,16/9);display:block;overflow:hidden;background:var(--vw-skel);border:1px solid var(--vw-line);border-radius:3px}
.vw-rail button[aria-current=true] .vw-thb{border-color:var(--vw-acc);box-shadow:0 0 0 1px var(--vw-acc)}
.vw-rail button[aria-current=true]{color:var(--vw-ink)}
.vw-ob{gap:6px;padding:0 8px}
.vw-ob .vw-ot{font-weight:500}
.vw-l{gap:4px}
.vw-ol{position:absolute;z-index:3;left:0;top:var(--vw-h);bottom:0;width:240px;box-sizing:border-box;padding:8px 6px;overflow:auto;display:none;flex-direction:column;gap:1px;background:var(--vw-bg);color:var(--vw-ink);border-right:1px solid var(--vw-line);font-family:var(--nx-view-font,inherit);font-size:13px;line-height:1.35}
:host([data-vw-ol]) .vw-ol{display:flex}
:host([data-vw-ol][data-vw-sheet]) .vw-ol{z-index:5;width:100%;border-right:0}
.vw-oi{all:unset;box-sizing:border-box;display:block;flex:none;padding:6px 10px;border-radius:var(--vw-r);color:var(--vw-muted);cursor:pointer;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;border-left:2px solid transparent}
.vw-oi:hover{background:var(--vw-s2);color:var(--vw-ink)}
.vw-oi[data-l="0"]{font-weight:600;color:var(--vw-ink)}
.vw-oi[data-l="2"]{padding-left:22px}
.vw-oi[data-l="3"]{padding-left:34px}
.vw-oi[aria-current=location]{color:var(--vw-ink);font-weight:500;background:var(--vw-s2);border-left-color:var(--vw-acc)}
@container vw (max-width:560px){
.vw-ob .vw-ot{display:none}
.vw-zoom{display:none}
.vw-mz{display:flex!important}
.vw-name{max-width:100%}
.vw[data-find] :is(.vw-l,.vw-c){display:none}
.vw[data-find]{grid-template-columns:minmax(0,1fr)}
.vw[data-find] .vw-r{justify-self:stretch}
.vw[data-find] .vw-qw{flex:1}
.vw[data-find] .vw-q{width:100%}
}
@container vw (max-width:420px){.vw-name{display:none}.vw-l{min-width:0}}
@media (pointer:coarse){
.vw-b{min-width:44px;height:44px;margin:calc((var(--vw-h) - 44px) / 2) 0}
.vw-oi{padding-top:12px;padding-bottom:12px}
.vw-menu button{min-height:44px}
.vw-q,.vw-sel{height:36px}
}
.vw-msg{position:absolute;z-index:2;inset:var(--vw-h) 0 0 0;box-sizing:border-box;container-type:size;display:block;padding:0;background:var(--vw-bg);color:var(--vw-ink);font-size:13px;line-height:1.4;font-family:var(--nx-view-font,inherit)}
.vw-msg[hidden]{display:none}
.vw-sk{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;animation:vw-pulse 1.2s ease-in-out infinite}
.vw-sk[data-layout=page],.vw-sk[data-layout=slide]{background:var(--vw-desk)}
.vw-sk i{display:block;background:var(--vw-skel)}
.vw-sk[data-layout=page] i{width:min(816px,calc(100cqw - 48px));aspect-ratio:8.5/11;max-height:calc(100cqh - 24px);align-self:flex-start;margin-top:24px;background:var(--vw-bg);box-shadow:0 0 0 1px var(--vw-line)}
.vw-sk[data-layout=slide] i{width:min(calc(100cqw - 48px),calc((100cqh - 48px) * 16 / 9));aspect-ratio:16/9;background:var(--vw-bg);box-shadow:0 0 0 1px var(--vw-line)}
.vw-sk[data-layout=grid]{align-items:stretch;background:var(--vw-bg)}
.vw-sk[data-layout=grid] i{flex:1;background-image:linear-gradient(var(--vw-line) 1px,transparent 1px),linear-gradient(90deg,var(--vw-line) 1px,transparent 1px);background-size:100% 20px,64px 100%;opacity:.55;background-color:transparent}
@media (pointer:fine){
:host([view-density=compact]) .vw-b{min-width:28px;height:28px}
:host([view-density=compact]) .vw-seg button{height:26px;line-height:26px}
:host([view-density=compact]) .vw-name{line-height:28px}
:host([view-density=compact]) .vw-q,:host([view-density=compact]) .vw-sel{height:26px}
}
@keyframes vw-pulse{0%,100%{opacity:1}50%{opacity:.55}}
@media (prefers-reduced-motion:reduce){.vw-sk{animation:none}.vw-menu,.vw-rail,.vw{transition:none}}
.vw-st{position:absolute;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;padding:24px;text-align:center}
.vw-st p{margin:0;max-width:28em;font-size:13px}
.vw-st small{font-size:12px;color:var(--vw-muted)}
.vw-st button{all:unset;box-sizing:border-box;margin-top:4px;min-height:32px;padding:0 14px;display:inline-flex;align-items:center;border:1px solid var(--vw-line);border-radius:6px;color:var(--vw-ink);cursor:pointer;font:inherit;font-size:13px}
.vw-st button:hover{background:var(--vw-s2)}
@media (pointer:coarse){.vw-st button{min-height:44px}}
`;

/** Install the sheet once per shadow root. */
export function ensureStyle(root) {
  if (root.querySelector("style[data-nx-view]")) return;
  const st = document.createElement("style");
  st.setAttribute("data-nx-view", "");
  st.textContent = CSS;
  root.prepend(st);
}
