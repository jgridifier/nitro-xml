// SPDX-License-Identifier: MIT
// Embedded toolbar skin: a single-row "simplified ribbon" (icon buttons, thin dividers, More menu).
// Theme with --nx-* custom properties (docs/theme.md) or ::part(embedded-*).
export const CSS = `
.nx{--a:var(--nx-accent,#c43e1c);--bg:var(--nx-bg-subtle,#f3f2f1);--surf:var(--nx-bg,#fff);--fg:var(--nx-ink,var(--nx-fg,#242424));--mut:var(--nx-ink-muted,#605e5c);--bd:var(--nx-border,#d1d1d1);--r:var(--nx-radius,4px);--r2:var(--nx-radius-lg,calc(var(--r) + 2px));--d1:var(--nx-dur-1,80ms);--d2:var(--nx-dur-2,150ms);--ez-out:var(--nx-ease-out,cubic-bezier(.1,.9,.2,1));--focus:var(--nx-focus,var(--a));--fi:var(--nx-focus-inner,var(--bg));--sp:var(--nx-space,8px);--sh:var(--nx-shadow,var(--nx-elev-3,0 8px 24px rgba(0,0,0,.22)));--fnt:var(--nx-font-sans,"Segoe UI","Segoe UI Variable Text",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif);--t-xs:var(--nx-text-xs,11px);--t-sm:var(--nx-text-sm,12px);--xve-header-bg:var(--bg);--xve-header-fg:color-mix(in srgb,var(--fg) 65%,var(--bg));--xve-header-line:var(--bd);--xve-header-active-bg:color-mix(in srgb,var(--a) 14%,var(--bg));--xve-header-full-bg:color-mix(in srgb,var(--a) 22%,var(--bg));--xve-selection-border:var(--a);--xve-selection:color-mix(in srgb,var(--a) 14%,transparent);--hv:color-mix(in srgb,var(--fg) 9%,transparent);position:relative;display:flex;align-items:center;flex:none;overflow:visible;gap:2px;height:40px;padding:0 calc(var(--sp) * 0.75);background:var(--bg);color:var(--fg);border-bottom:1px solid var(--bd);font:var(--t-sm)/1.35 var(--fnt);min-width:0}
.nx[data-fmt=docx]{--a:var(--nx-accent,#185abd)}.nx[data-fmt=xlsx]{--a:var(--nx-accent,#107c41)}
.nx-g{display:flex;align-items:center;flex:none;gap:1px;padding:0 calc(var(--sp) * 0.5) 0 0;margin-right:calc(var(--sp) * 0.5);position:relative}
.nx-g:not(:last-of-type)::after{content:"";position:absolute;right:0;top:9px;bottom:9px;width:1px;background:var(--bd)}
.nx-g[hidden],.nx-r[hidden],.nx-b[hidden],.nx-more[hidden],.nx-pop[hidden]{display:none}
.nx-row{display:flex;align-items:center;gap:1px}
.nx-cap{display:none}
.nx-b{all:unset;box-sizing:border-box;display:flex;align-items:center;justify-content:center;gap:calc(var(--sp) * 0.75);min-width:32px;height:32px;padding:0 calc(var(--sp) * 0.75);border:1px solid transparent;border-radius:var(--r);cursor:pointer;color:inherit;font:inherit}
.nx-b svg{width:20px;height:20px;fill:none;stroke:var(--nx-icon,currentColor);stroke-width:var(--nx-icon-stroke,1.25);stroke-linecap:round;stroke-linejoin:round;flex:none}
.nx-b svg *{vector-effect:non-scaling-stroke}
.nx-b svg .a{stroke:var(--nx-icon-accent,var(--a))}
.nx-l{display:none}
.nx-b[data-hcmd]{white-space:nowrap}
.nx-b[data-hcmd] .nx-l{display:inline}
.nx-b:hover:not(:disabled){background:var(--hv)}
.nx-b:active:not(:disabled){background:color-mix(in srgb,var(--fg) 16%,transparent)}
.nx-b[aria-pressed=true]{background:color-mix(in srgb,var(--a) 16%,var(--bg));border-color:var(--a)}
.nx-b:focus-visible{outline:2px solid var(--focus);outline-offset:-1px;box-shadow:inset 0 0 0 2px var(--fi)}
.nx-b:disabled{opacity:.4;cursor:default}
@keyframes nx-in{from{opacity:0;transform:translateY(-4px)}}
.nx-b,.chrome .t button{transition:background-color var(--d1,80ms) linear,border-color var(--d1,80ms) linear,color var(--d1,80ms) linear}
.nx-b:active{transition-duration:0s}
.nx-pop:not([hidden]){animation:nx-in var(--d2) var(--ez-out)}
@media(prefers-reduced-motion:reduce){.nx{--d1:.01ms;--d2:.01ms}.chrome .t button{transition-duration:.01ms}}
.nx-r{min-width:3.2em;text-align:center;font-variant-numeric:tabular-nums;padding:0 2px}
.nx[data-size=compact] .nx-b{min-width:28px;padding:0 calc(var(--sp) * 0.5)}
.nx[data-size=compact] .nx-r{min-width:2.8em}
.nx-more{position:relative;display:flex;align-items:center;margin-left:auto}
.nx-pop{position:absolute;right:0;top:100%;z-index:10;display:flex;flex-direction:column;width:min(332px,calc(100vw - 16px));max-height:min(70vh,560px);overflow:auto;overscroll-behavior:contain;gap:calc(var(--sp) * 0.75);padding:calc(var(--sp) * 0.75);background:var(--nx-surface-2,var(--surf));border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.nx-pop .nx-g{flex:none;padding:0;margin:0;flex-direction:column;align-items:stretch}
.nx-pop .nx-g::after{display:none}
.nx-pop .nx-cap{display:block;text-align:left;color:var(--mut);font-size:var(--t-xs);padding:0 0 2px}
.nx-pop .nx-row{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:1px}
.nx-pop .nx-b{justify-content:flex-start}
.nx-pop .nx-l{display:inline}
:host([data-nx]) .chrome .b,:host([data-nx]) .chrome .d,:host([data-nx]) .chrome .xve-ribbon,:host([data-nx]) .chrome .xfb-save{display:none!important}
:host([data-nx=pptx]) .chrome .t,:host([data-nx=docx]) .chrome .t{display:none}
@media(pointer:coarse){
.nx{height:52px}
.nx-b{min-width:44px;height:44px}
.nx[data-size=compact] .nx-b{min-width:40px}
.nx-g:not(:last-of-type)::after{top:12px;bottom:12px}
.chrome .t button{padding:13px 14px}
.chrome .f input,.chrome .f button{height:44px}
.chrome .f button{min-width:44px}
}
@media(max-width:480px){.nx{padding:0 calc(var(--sp) * 0.5)}.nx-g{margin-right:2px;padding-right:2px}}
.chrome .f{background:var(--nx-bg-subtle,#f3f2f1);color:var(--nx-ink,var(--nx-fg,#242424));border-bottom:1px solid var(--nx-border,#e1dfdd);font:var(--nx-text-sm,12px)/1.35 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif)}
.chrome .f input,.chrome .f button{border:1px solid var(--nx-border,#e1dfdd);border-radius:var(--nx-radius,4px);background:var(--nx-bg,#fff);color:inherit;font:inherit}
.chrome .t{gap:2px;padding:0 calc(var(--nx-space,8px) * 0.75);border-top:1px solid var(--nx-border,#e1dfdd);border-bottom:0;background:var(--nx-bg-subtle,#f3f2f1);font:var(--nx-text-sm,12px)/1.35 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif)}
.chrome .t button{font:inherit;padding:5px calc(var(--nx-space,8px) * 1.5);border:0;border-radius:0;background:transparent;color:var(--nx-ink,var(--nx-fg,#242424));cursor:pointer}
.chrome .t button:hover{background:color-mix(in srgb,var(--nx-ink,var(--nx-fg,#242424)) 9%,transparent)}
.chrome .t button[aria-current=true]{color:var(--nx-accent,#107c41);box-shadow:inset 0 -2px 0 var(--nx-accent,#107c41)}
`;
