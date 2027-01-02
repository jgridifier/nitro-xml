// SPDX-License-Identifier: MIT
// Office-style frame for a Nitro viewer element: title bar, tabs, ribbon, panes, status bar.
// Chrome is themed by --nx-* tokens (docs/theme.md; presets in ../theme.js); every colour, font,
// type scale step, spacing, radius and shadow below derives from them. Document/paint canvases are never recoloured.
// Intentional constants: dirty/clean/error status colours (semantic, not brand), and `.th[data-live]` (a painted
// slide thumbnail: document surface, so it stays white under any theme).
export const CSS = `
.ox{container:ox/inline-size;color-scheme:var(--nx-scheme,light);position:relative;min-width:0;overflow:hidden;--acc:var(--nx-accent,#185abd);--acf:var(--nx-accent-contrast,#fff);--tb:var(--nx-titlebar,var(--acc));--tbf:var(--nx-titlebar-ink,var(--acf));--bg:var(--nx-bg,#fff);--rbn:var(--nx-bg,#fafafa);--tabs:var(--nx-bg-subtle,#f3f2f1);--fg:var(--nx-ink,#242424);--mut:var(--nx-ink-muted,#605e5c);--bd:var(--nx-border,#e1dfdd);--hov:var(--nx-hover,color-mix(in srgb,var(--fg) 8%,var(--bg)));--press:var(--nx-pressed,color-mix(in srgb,var(--hov) 70%,var(--acc)));--acc-h:var(--nx-accent-hover,color-mix(in srgb,var(--acc) 88%,#000));--acc-p:var(--nx-accent-pressed,color-mix(in srgb,var(--acc) 80%,#000));--dis:var(--nx-ink-disabled,color-mix(in srgb,var(--fg) 42%,var(--bg)));--bds:var(--nx-border-strong,var(--bd));--focus:var(--nx-focus,var(--acc));--fi:var(--nx-focus-inner,var(--bg));--sel:var(--nx-sel,color-mix(in srgb,var(--acc) 14%,var(--bg)));--canvas:var(--nx-canvas,#e6e6e6);--xve-header-bg:var(--tabs);--xve-header-fg:var(--mut);--xve-header-line:var(--bd);--xve-header-active-bg:var(--sel);--xve-header-full-bg:color-mix(in srgb,var(--acc) 22%,var(--tabs));--xve-selection-border:var(--acc);--xve-selection:color-mix(in srgb,var(--acc) 14%,transparent);--dng:var(--nx-danger,#d13438);--shd:color-mix(in srgb,var(--fg) 18%,transparent);scrollbar-color:color-mix(in srgb,var(--fg) 35%,var(--bg)) transparent;--st:var(--tabs);--ico:var(--nx-icon,var(--fg));--ica:var(--nx-icon-accent,var(--acc));--icw:var(--nx-icon-stroke,1.25);--ok:var(--nx-ok,#9be4b4);--warn:var(--nx-warn,#ffd166);--err:var(--nx-danger,#d13438);--r:var(--nx-radius,4px);--rs:var(--nx-radius-sm,2px);--r2:var(--nx-radius-lg,calc(var(--r) + 2px));--rf:var(--nx-radius-full,999px);--sp:var(--nx-space,8px);--sh:var(--nx-shadow,var(--nx-elev-3,0 8px 24px rgba(0,0,0,.22)));--sh1:var(--nx-elev-1,0 1px 2px color-mix(in srgb,var(--fg) 16%,transparent));--sh4:var(--nx-elev-4,0 8px 24px rgba(0,0,0,.28));--scrim:var(--nx-scrim,rgba(0,0,0,.25));--d1:var(--nx-dur-1,80ms);--d2:var(--nx-dur-2,150ms);--d3:var(--nx-dur-3,200ms);--d4:var(--nx-dur-4,300ms);--ez:var(--nx-ease,cubic-bezier(.33,0,.67,1));--ez-out:var(--nx-ease-out,cubic-bezier(.1,.9,.2,1));--ez-in:var(--nx-ease-in,cubic-bezier(.9,.1,1,.2));--fnt:var(--nx-font-sans,"Segoe UI","Segoe UI Variable Text",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif);--mono:var(--nx-font-mono,ui-monospace,"SFMono-Regular",Menlo,Consolas,monospace);--t-xs:var(--nx-text-xs,11px);--t-sm:var(--nx-text-sm,12px);--t-md:var(--nx-text-md,13px);--t-lg:var(--nx-text-lg,18px);--ox-st:var(--st);--ox-bd:var(--bd);--ox-fg:var(--fg);--ox-bg:var(--bg);--ox-canvas:var(--canvas);--ox-font:var(--fnt);--ox-mono:var(--mono);--ox-t-xs:var(--t-xs);--ox-t-sm:var(--t-sm);--ox-t-md:var(--t-md);--ox-sp:var(--sp);--ox-radius:var(--r);
display:flex;flex-direction:column;width:100%;height:100%;min-height:0;background:var(--bg);color:var(--fg);font:var(--t-sm)/1.35 var(--fnt)}
.ox[data-app=pptx]{--acc:var(--nx-accent,#c43e1c)}.ox[data-app=xlsx]{--acc:var(--nx-accent,#107c41)}
.ox button{font:inherit;color:inherit}
.ox svg{width:20px;height:20px;fill:none;stroke:var(--ico);stroke-width:var(--icw);stroke-linecap:round;stroke-linejoin:round;flex:none}
.ox svg *{vector-effect:non-scaling-stroke}
.ox svg .a{stroke:var(--ica)}
/* pictures the engine draws (shapes, rule icons, SmartArt, table styles) are not line icons: their strokes are their own */
.ox :is(.sgi,.cfp,.sa-prev,.tgi) svg{stroke:none;stroke-width:1}
.ox :is(.sgi,.cfp,.sa-prev,.tgi) svg *{vector-effect:none}
/* title bar */
.tb{display:flex;align-items:center;gap:calc(var(--sp) * 0.75);height:40px;padding:0 var(--sp) 0 calc(var(--sp) * 1.25);background:var(--tb);color:var(--tbf)}
.tb .ib svg,.tb .ib svg .a{stroke:var(--tbf)}
.tile{display:grid;place-items:center;width:24px;height:24px;border-radius:var(--r);background:var(--tbf);color:var(--tb);font:700 var(--t-md)/1 var(--fnt);flex:none}
.tb .ib{all:unset;box-sizing:border-box;display:grid;place-items:center;width:30px;height:30px;border-radius:var(--r);cursor:pointer}
.tb .ib:hover:not(:disabled){background:color-mix(in srgb,var(--tbf) 18%,transparent)}
.tb .ib:disabled{opacity:.5;cursor:default}
.tb .ib[aria-pressed=true]{background:color-mix(in srgb,var(--tbf) 28%,transparent)}
.tb .qat{display:flex;gap:1px}
.tb .qat .ib{width:28px;height:28px;position:relative}
.tb .qat .ib svg{width:16px;height:16px}
.tb .qat .ib.uha{width:14px;margin-left:-3px}
.tb .qat .ib.uha svg{width:10px;height:10px}
.dm.uhm{min-width:200px}
.dm.uhm button[data-on]{background:var(--sel)}
.dm.uhm .uhf{padding:calc(var(--sp) * 0.75) calc(var(--sp) * 1.75);border-top:1px solid var(--bd);font-size:var(--t-sm);color:var(--mut,inherit)}
.ox[data-dirty] .qat .ib:first-child::after{content:"";position:absolute;top:3px;right:3px;width:8px;height:8px;border-radius:50%;background:var(--warn);box-shadow:0 0 0 2px var(--tb)}
.tb .sep{width:1px;height:18px;background:color-mix(in srgb,var(--tbf) 35%,transparent);margin:0 calc(var(--sp) * 0.5)}
.tb .doc{display:flex;align-items:baseline;gap:var(--sp);min-width:0;flex:0 1 auto;font-size:var(--t-md)}
.tb .doc h1{margin:0;min-width:0;font:inherit;font-size:var(--t-md);font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:26vw}
.tb .doc i{font-style:normal;font-size:var(--t-sm);white-space:nowrap;opacity:.92}
.tb .doc i[data-s=dirty]::before,.tb .doc i[data-s=clean]::before{content:"";display:inline-block;width:7px;height:7px;margin-right:calc(var(--sp) * 0.75);border-radius:50%;background:var(--ok);vertical-align:1px}
.tb .doc i[data-s=dirty]::before{background:var(--warn);box-shadow:0 0 0 2px color-mix(in srgb,var(--warn) 35%,transparent)}
.tb .doc i[data-s=dirty]{font-weight:600}
.tb .doc i[data-s=ro]{padding:1px var(--sp);border:1px solid color-mix(in srgb,var(--tbf) 55%,transparent);border-radius:var(--rf);font-size:var(--t-xs);cursor:help}
.tb .grow{flex:1 1 0}
.tb .srch{flex:0 1 420px;position:relative;display:flex;align-items:center;margin:0 auto;width:100%}
.tb .srch svg{position:absolute;left:var(--sp);width:16px;height:16px;stroke:var(--mut);pointer-events:none}.tb .srch svg .a{stroke:var(--mut)}
.tb .srch input{all:unset;box-sizing:border-box;width:100%;height:28px;padding:0 calc(var(--sp) * 1.25) 0 calc(var(--sp) * 3.75);border-radius:var(--r);background:color-mix(in srgb,var(--bg) 94%,transparent);color:var(--fg);border:1px solid color-mix(in srgb,var(--tbf) 14%,transparent);font-size:var(--t-sm);cursor:text}
.tb .srch input::placeholder{color:var(--mut)}
.tb .srch input:focus{background:var(--bg);outline:2px solid var(--tbf);outline-offset:1px}
.tb .seg{flex:none;display:flex;border:1px solid color-mix(in srgb,var(--tbf) 55%,transparent);border-radius:var(--r);overflow:hidden}
.tb .seg button{all:unset;box-sizing:border-box;padding:calc(var(--sp) * 0.5) calc(var(--sp) * 1.25);font-size:var(--t-sm);cursor:pointer}
.tb .seg button:hover{background:color-mix(in srgb,var(--tbf) 18%,transparent)}
.tb .seg button[aria-pressed=true]{background:var(--tbf);color:var(--tb)}
.demo{flex:none;display:flex;justify-content:flex-end;gap:var(--sp);align-items:center;min-height:28px;padding:0 var(--sp);background:var(--tabs);border-bottom:1px solid var(--bd);font-size:var(--t-xs)}
.demo a{white-space:nowrap;color:var(--mut);text-decoration:underline;padding:2px var(--sp);min-height:24px;box-sizing:border-box;display:inline-flex;align-items:center;border-radius:var(--r)}
.demo a:hover{background:var(--hov);color:var(--fg)}
/* tabs */
.tabs{display:flex;align-items:stretch;height:36px;padding:0 calc(var(--sp) * 2 + 30px) 0 var(--sp);background:var(--tabs);border-bottom:1px solid var(--bd)}
.tabs [role=tab],.tabs .file{all:unset;box-sizing:border-box;position:relative;flex:none;display:flex;flex-direction:column;align-items:center;justify-content:center;white-space:nowrap;padding:0 calc(var(--sp) * 1.75);font-size:var(--t-md);cursor:pointer;color:var(--mut)}
/* The selected tab is bold: its bold width is kept in every tab, so picking one does not push the others aside. */
.tabs [role=tab]::before{content:attr(data-t);content:attr(data-t) / "";height:0;overflow:hidden;visibility:hidden;font-weight:600}
/* A strip wider than the window scrolls sideways and fades where more tabs follow (data-more, fit.js); it ends before the collapse button. */
.tabs [role=tablist]{min-width:0;overflow-x:auto;overflow-y:hidden;scrollbar-width:none;overscroll-behavior-x:contain}
.tabs [role=tablist]::-webkit-scrollbar{display:none}
.tabs [role=tablist][data-more]{mask-image:linear-gradient(to right,black calc(100% - 28px),transparent)}
.tabs [role=tab]:hover{background:var(--hov);color:var(--fg)}
.tabs .file:hover{background:var(--acc-h)}
.tabs [role=tab][aria-selected=true]{color:var(--acc);font-weight:600}
.tabs [role=tab][aria-selected=true]::after{content:"";position:absolute;left:0;right:0;bottom:0;height:2.5px;border-radius:var(--rs) var(--rs) 0 0;background:var(--acc)}
.tabs .file{flex-direction:row;font-weight:600;color:var(--acf);background:var(--acc);margin-right:var(--sp);padding:0 calc(var(--sp) * 2);border-radius:0;align-self:stretch}
.tabs .file[aria-expanded=true]{background:var(--acc-p)}
.tabs .grow{flex:1}
/* The collapse button follows the panel in DOM (Tab goes tabs -> panel -> collapse) but is painted over the tab row. */
.rib{display:grid;grid-template-columns:minmax(0,1fr)}
.rib>.tabs,.rib>.col{grid-area:1/1}
.rib>.rbn{grid-area:2/1}
.rib>.col{all:unset;grid-area:1/1;display:grid;place-items:center;width:30px;cursor:pointer;border-radius:var(--r);justify-self:end;margin-right:8px;align-self:center;height:28px}
.rib>.col:hover{background:var(--hov)}
.rib>.col svg{width:16px;height:16px}
/* Points down while the ribbon is away: a press brings it back. */
.rib>.col[data-away] svg{transform:rotate(180deg)}
.fm{position:absolute;z-index:30;box-sizing:border-box;width:min(320px,calc(100vw - 16px));padding:calc(var(--sp) * 0.5) 0;background:var(--nx-surface-2,var(--bg));border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.fm[hidden]{display:none}
.cfd{position:absolute;z-index:40;inset:0;display:grid;place-items:start center;padding-top:72px;background:var(--scrim)}
.cfd-b{display:grid;gap:10px;width:min(420px,92vw);padding:16px;background:var(--nx-surface-3,var(--bg));border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh4);color:var(--fg,inherit);font-size:var(--t-md)}
.cfd h2{margin:0;font-size:15px}
.cfd label{display:grid;gap:4px}
.cfd [hidden]{display:none}
.cfd select,.cfd textarea,.cfd input:not([type=checkbox]){box-sizing:border-box;width:100%;padding:6px 8px;font:inherit}
.cfd .cfd-chk{display:flex;align-items:center;gap:6px}
.cfd-h{margin:0;color:var(--mut);font-size:var(--nx-text-xs,11px)}
.cfd-t{display:flex;flex-wrap:wrap;gap:6px}
.cfd-t button{padding:3px 8px;border:1px solid var(--bd);border-radius:var(--r);background:transparent;color:inherit;font-size:var(--t-sm);cursor:pointer}
.cfd-a{display:flex;justify-content:flex-end;gap:8px}
.cfd-a button{padding:6px 16px;border:1px solid var(--bd);border-radius:var(--r);background:var(--nx-surface-1,var(--bg));color:inherit;font:inherit;cursor:pointer}
.cfd-a button:hover:not(:disabled){background:var(--hov)}
.cfd-a button[data-a=ok]:not(:disabled){border-color:var(--acc);background:var(--acc);color:var(--acf)}
.cfd-a button:disabled{opacity:.5;cursor:default}
.ic-b{width:min(560px,94vw)}
.ic-list{max-height:min(55vh,24rem);overflow:auto}
.ic-list h3{margin:8px 0 4px;font-size:var(--t-sm);color:var(--mut)}
.ic-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(48px,1fr));gap:4px}
.ic{display:grid;place-items:center;aspect-ratio:1;padding:6px;background:var(--nx-surface-1,var(--bg));border:1px solid var(--bd);border-radius:var(--r);cursor:pointer}
.ic img{width:100%;height:100%}
.ic-grid .ic{background:#fff}
.ic-grid .sym{background:var(--nx-surface-1,var(--bg));color:inherit;font-size:1.25rem;line-height:1}
.ic[aria-pressed=true]{border-color:var(--acc);box-shadow:inset 0 0 0 1px var(--acc)}
.cd-grid{display:grid;gap:1px;max-height:min(50vh,20rem);overflow:auto;background:var(--bd);border:1px solid var(--bd)}
.cfd .cd-grid input{width:100%;min-width:0;padding:4px 6px;border:0;border-radius:0;background:var(--nx-surface-1,var(--bg));color:inherit}
.cfd .cd-grid [data-r="0"] input,.cfd .cd-grid input:first-child{font-weight:600}
.dm{position:absolute;z-index:30;min-width:176px;max-height:min(70vh,26rem);overflow-y:auto;padding:calc(var(--sp) * 0.5) 0;background:var(--nx-surface-2,var(--bg));border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.dm[hidden]{display:none}
.dm button{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:var(--sp);width:100%;padding:calc(var(--sp) * 0.75) calc(var(--sp) * 1.75);font-size:var(--t-sm);cursor:pointer}
.dm button svg{width:16px;height:16px}
.dm button:hover:not(:disabled){background:var(--hov)}
.dm button .ssw{flex:none;width:34px;height:20px;border:1.5px solid;border-radius:var(--r);font:600 10px/17px sans-serif;text-align:center;font-style:normal}.dm button .wsw{flex:none;width:34px;height:24px;border:1px solid var(--bd);font:700 20px/22px Calibri,sans-serif;text-align:center;font-style:normal;paint-order:stroke fill}.dm button .csw{flex:none;display:flex;width:64px;height:14px;border:1px solid var(--bd)}.dm button .csw b{flex:1}.dm button .tsw{flex:none;width:30px;height:20px;border:1px solid var(--bd);background:linear-gradient(var(--h) 0 5px,var(--a) 5px 10px,var(--b) 10px 15px,var(--a) 15px)}
/* Multilevel List: a tile for each list, its first three levels with a line of text each. */
.dm.lvg:not([hidden]){display:grid;grid-template-columns:repeat(3,96px);gap:var(--sp);padding:var(--sp)}
.dm.lvg button{flex-direction:column;align-items:stretch;gap:2px;padding:calc(var(--sp) * 0.75);border:1px solid var(--bd);border-radius:var(--r);background:var(--nx-surface-1,var(--bg));font-size:var(--t-xs);text-align:center}
.dm.lvg button:hover:not(:disabled){background:var(--hov)}
.dm.lvg button[aria-checked=true]{border-color:var(--acc);box-shadow:inset 0 0 0 1px var(--acc)}
.dm.lvg button[aria-checked=true]::before{content:none}
.lvs{display:flex;flex-direction:column;justify-content:space-evenly;height:54px;font:11px/16px Calibri,sans-serif}
.lvs b{display:flex;align-items:center;gap:4px;font-weight:400;white-space:nowrap;overflow:hidden}
.lvs b:nth-child(2){padding-left:8px}.lvs b:nth-child(3){padding-left:16px}
.lvs b::after{content:"";flex:1;min-width:10px;border-top:1px solid var(--mut);opacity:.6}
.lvs b:only-child{justify-content:center;font-size:13px}.lvs b:only-child::after{content:none}
.dm button.sg{display:flex;align-items:center;gap:var(--sp)}
.dm button.sg svg{width:20px;height:20px;flex:none;fill:none;stroke:currentColor;stroke-width:var(--icw);stroke-linecap:round;stroke-linejoin:round}
.dm button.sg svg .a{stroke:var(--ica)}
.dm button:disabled{opacity:.42;cursor:default}
.dm button.hasm{padding-right:calc(var(--sp) * 1.25)}
.dm button.hasm::after{content:"";box-sizing:border-box;flex:none;width:6px;height:6px;margin-left:auto;border:solid var(--mut);border-width:1px 1px 0 0;transform:rotate(45deg)}
/* The tick stands in the row's own margin, so a ticked entry stays in line with the others. */
.dm button[aria-checked=true]{position:relative}
.dm button[aria-checked=true]::before{content:"\\2713";content:"\\2713" / "";position:absolute;left:calc(var(--sp) * 0.4)}
.dm button:focus-visible{outline:0;background:var(--sel);box-shadow:inset 3px 0 0 var(--acc)}
/* file-menu card items: icon + title on row 1, description on row 2 */
.fm button{all:unset;box-sizing:border-box;display:flex;flex-wrap:wrap;align-items:center;gap:2px calc(var(--sp) * 1.5);width:100%;padding:calc(var(--sp) * 1.125) calc(var(--sp) * 2);font-size:var(--t-md);cursor:pointer}
.fm button svg{flex:none;align-self:flex-start;margin-top:1px}
.fm button:hover,.fm button:focus-visible{background:var(--hov)}
.fm small{flex-basis:100%;padding-left:calc(var(--sp) * 4);color:var(--mut);font-size:var(--t-xs);line-height:1.3;margin-top:1px}
/* ribbon */
.rbn{display:flex;align-items:stretch;gap:0;min-height:92px;padding:calc(var(--sp) * 0.5) var(--sp) 0;background:var(--rbn);border-bottom:1px solid var(--bd);overflow-x:auto;overflow-y:hidden;scrollbar-width:thin}
.rbn[hidden]{display:none}
.rg{display:flex;flex-direction:column;flex:none;padding:0 calc(var(--sp) * 0.75);border-right:1px solid var(--bd)}
.rg:last-child{border-right:0}
.rg[hidden]{display:none}
.rg .rr{display:flex;align-items:flex-start;gap:calc(var(--sp) * 0.25);flex:1;padding-top:calc(var(--sp) * 0.25)}
.rg .gl{text-align:center;color:var(--mut);font-size:var(--t-xs);line-height:15px;padding:calc(var(--sp) * 0.375) calc(var(--sp) * 0.5) calc(var(--sp) * 0.5);white-space:nowrap}
.rg .col2{display:flex;flex-direction:column;align-self:stretch}
.rb{all:unset;box-sizing:border-box;display:flex;align-items:center;border:1px solid transparent;border-radius:var(--r);cursor:pointer;color:var(--fg)}
.rb.lg{flex-direction:column;justify-content:flex-start;gap:calc(var(--sp) * 0.375);min-width:50px;height:66px;padding:calc(var(--sp) * 0.5) calc(var(--sp) * 0.75) 0;text-align:center}
.rb.lg svg{width:24px;height:24px}
/* The name of a large button: two lines, a menu's arrow at the end of the second (big-label.js). */
.ll{display:flex;flex-direction:column;align-items:center;line-height:15px}
.ll>span:not(.lt){display:flex;align-items:center;justify-content:center;gap:3px;min-height:15px}
.rb.sm{justify-content:center;gap:calc(var(--sp) * 0.5);min-width:26px;height:26px;padding:0 calc(var(--sp) * 0.5)}
.rb.sm svg{width:16px;height:16px}
.rb.sm.wide{justify-content:space-between;width:100%;min-width:118px;padding:0 calc(var(--sp) * 0.75) 0 var(--sp);border-color:var(--bd);background:var(--bg)}
.rb.sm.wide span{flex:1;text-align:left}
.rb.sm.lbl{justify-content:flex-start;width:100%;padding:0 6px;gap:5px}
.rb.sm.gal{min-width:64px;padding:0 var(--sp);border-color:var(--bd);background:var(--bg);justify-content:flex-start}
.rb.gal span{overflow:hidden;text-overflow:ellipsis}
/* Word's Styles gallery: two rows show, the rest scrolls (the caret's style is kept in view), and the arrow lists them all. */
/* One framed box of tiles, as Word draws it: the frame is on the gallery, and only the current style has an outline. */
.ox .rg .rr:has(>.rb[data-testid="ribbon-command-styles-more"]) .col2{display:block;padding:0;height:56px;box-shadow:0 0 0 1px var(--bd);border-radius:var(--r) 0 0 var(--r);background:var(--bg);overflow-y:auto;overscroll-behavior:contain;scrollbar-width:none;scroll-snap-type:y mandatory}
.ox .rg .rr:has(>.rb[data-testid="ribbon-command-styles-more"]) .col2>.r1{height:28px;scroll-snap-align:start}
.ox .rg .rr:has(>.rb[data-testid="ribbon-command-styles-more"]) .col2>.r1>.rb.sm{height:26px;padding:0 calc(var(--sp) * 0.625);line-height:1.2;background:transparent}
.ox .rb.sm.gal:not(:hover):not([aria-pressed=true]){border-color:transparent}
.rg .rr:has(>.rb[data-testid="ribbon-command-styles-more"]) .r1>.rb{flex:1 0 76px;max-width:104px}
.rb.lg[data-testid="ribbon-command-styles-more"]{order:1;min-width:18px;width:18px;height:56px;padding:0;justify-content:center;border:0;border-radius:0 var(--r) var(--r) 0;box-shadow:0 0 0 1px var(--bd)}
.rb.g-title span{font-size:14px;font-weight:300}
.rb.g-h1 span{font-size:14px;font-weight:700}
.rb.g-h2 span{font-size:var(--t-md);font-weight:700}
.rb.g-h3 span{font-size:var(--t-sm);font-weight:700;font-style:italic}
/* A menu arrow is a quiet mark beside the name, never heavier than the icon it belongs to. */
.rb.dd svg:last-child,.rgc svg:last-child{width:12px;height:12px;stroke:var(--mut)}
.rb.dd[data-testid="ribbon-command-borders-menu"]>svg:first-child,.rb.dd[data-testid="ribbon-command-merge-menu"]>svg:first-child{display:none}
.rb.sm.dd{padding:0 calc(var(--sp) * 0.5) 0 calc(var(--sp) * 0.625);gap:calc(var(--sp) * 0.25);min-width:auto}
.rb.sm.dd.arr{min-width:14px;width:14px;padding:0;justify-content:center;gap:0}
.rb.dd[aria-expanded=true]{background:var(--sel);border-color:var(--acc)}
/* Three stacked labelled buttons (Clipboard) fit the 66px a big button takes, so the ribbon keeps one height whatever a tab holds and the group's name shows. */
.ox .rb.sm.lbl{height:22px}
.ox .rg .col2:has(>.r1>.rb.lbl){gap:0;padding-top:0}
.ox .rg .r1:has(>.rb.lbl){min-height:22px}
.ox .rg .col2:has(>.r1:nth-child(3)){gap:0;padding-top:0}
.ox .rg .col2:has(>.r1:nth-child(3))>.r1{min-height:22px}
.ox .rg .col2:has(>.r1:nth-child(3)) .rb.sm{height:22px}
.spl{display:flex;flex-direction:column;align-items:stretch;min-width:50px;height:66px}
.spl>.rb.lg{height:auto;min-width:0;width:100%}
.spl>.split-main{padding:calc(var(--sp) * 0.5) calc(var(--sp) * 0.75) 0;height:31px}
.spl>.split-main>span{display:none}
.spl>.split-arrow{flex-direction:row;justify-content:center;align-items:flex-start;gap:calc(var(--sp) * 0.25);height:35px;padding:0 calc(var(--sp) * 0.5)}
.spl>.split-arrow>svg:first-child{display:none}
.fb{display:inline-flex;align-items:center;box-sizing:border-box;height:26px;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg)}
.fb:focus-within{border-color:var(--acc)}
.fb.font{width:130px}
.fb.size{width:56px}
input.rb.fbi{all:unset;box-sizing:border-box;flex:1;min-width:0;height:100%;padding:0 calc(var(--sp) * 0.75);font-size:var(--t-sm);color:var(--fg);cursor:text}
input.rb.fbi:disabled{opacity:.42;cursor:default}
.fb .rb.fba{height:24px;min-width:16px;width:16px;padding:0;justify-content:center;border-color:transparent}
.fb.szw{padding-left:calc(var(--sp) * 0.75)}
.fb .szl{font-size:var(--t-sm);color:var(--fg);white-space:nowrap}
input.rb.szi{all:unset;box-sizing:border-box;width:54px;height:100%;padding:0 calc(var(--sp) * 0.75);font-size:var(--t-sm);color:var(--fg);cursor:text;text-align:right}
input.rb.szi.tx{width:112px;text-align:left}
input.rb.szi:disabled{opacity:.42;cursor:default}
.fb .szs{display:inline-flex;flex-direction:column;height:24px}
.fb .szb{all:unset;box-sizing:border-box;width:16px;height:12px;display:flex;align-items:center;justify-content:center;cursor:pointer;color:var(--fg)}
.fb .szb svg{width:10px;height:10px}
.fb .szb:disabled{opacity:.42;cursor:default}
.fb .szb:hover:not(:disabled){background:var(--hov)}
.dm button.tx svg{display:none}
/* Colour split buttons (Font Color, Shape Fill, Shape Outline): the face and its arrow read as one control. */
.cps{display:inline-flex;align-items:center;min-width:0}
.cps:has(>.lbl){width:100%}
.cps>.rb.sm.lbl{width:auto;flex:1;min-width:0}
.cps>.rb.sm[data-sp=main]{position:relative}
.cps>.rb.sm.dd[data-sp=arrow]{min-width:14px;width:14px;padding:0;justify-content:center;gap:0}
.cps:hover>.rb:not(:disabled){background:var(--hov)}
.cpsw{position:absolute;left:calc(50% - 8px);bottom:1px;width:16px;height:3px;background:var(--cp,transparent);pointer-events:none}
.rb.lbl>.cpsw{left:6px}
.cpm{max-height:none;overflow:visible;padding:calc(var(--sp) * 1) 0;min-width:0}
.cpm-h{padding:4px calc(var(--sp) * 1.75) 2px;color:var(--mut);font-size:var(--t-xs)}
.cpm-g{display:grid;gap:2px;padding:2px calc(var(--sp) * 1.75) 6px}
.cpm-r{display:grid;grid-template-columns:repeat(10,18px);gap:2px}
.dm.cpm button.sw{display:block;height:18px;width:18px;padding:0;border:1px solid var(--bd);border-radius:var(--r);background:var(--c)}
.dm.cpm button.sw:hover:not(:disabled),.dm.cpm button.sw:focus-visible{background:var(--c);box-shadow:none;outline:2px solid var(--acc);outline-offset:1px}
.dm.cpm button.it.sub{justify-content:space-between}
.cpm-fly{position:absolute;min-width:150px;padding:calc(var(--sp) * 0.5) 0}
.cpm-ln{width:40px;height:8px;flex:none}
.cfd-e{margin:0;min-height:1.2em;color:var(--err);font-size:var(--t-xs)}
.cpd-prev{display:block;width:40px;height:18px;border:1px solid var(--bd)}
/* Layout galleries (New Slide, Layout): a grid of layout thumbnails with names. */
.lgm{max-height:none;overflow:visible;padding:calc(var(--sp) * 1) 0;min-width:0;background:var(--nx-surface-2,var(--bg))}
.lgm-h{padding:4px calc(var(--sp) * 1.75) 2px;color:var(--mut);font-size:var(--t-xs)}
.lgm-g{display:grid;grid-template-columns:repeat(3,152px);gap:6px;padding:4px calc(var(--sp) * 1.75) 6px}
.dm.lgm button.lgi{display:flex;flex-direction:column;align-items:stretch;gap:2px;height:auto;padding:2px;border:1px solid transparent;border-radius:var(--r);background:transparent}
.dm.lgm button.lgi::before{content:none;display:none}
.dm.lgm button.lgi:hover:not(:disabled){background:var(--hov)}
.dm.lgm button.lgi:focus-visible{outline:2px solid var(--focus);outline-offset:1px}
.dm.lgm button.lgi[aria-checked=true]{border-color:var(--acc);background:var(--sel)}
.lgi .th{display:block;position:relative;box-sizing:border-box;width:146px;aspect-ratio:var(--nx-slide-shape,16/9);overflow:hidden;border:1px solid var(--bd);background:var(--bg)}
.lgi .lgn{font-size:var(--t-xs);text-align:center;white-space:normal}
.lgm-s{height:1px;margin:4px 0;background:var(--bd)}
/* Format as Table gallery: Light, Medium and Dark sections of style thumbnails (7 across). The thumbnail is a sample table on document paper. */
.tgm{max-height:min(80vh,42rem);overflow-y:auto;padding:calc(var(--sp) * 1) 0;min-width:0;background:var(--nx-surface-2,var(--bg))}
.tgm-g{display:grid;grid-template-columns:repeat(7,auto);gap:4px;justify-content:start;padding:4px calc(var(--sp) * 1.75) 6px}
.dm.tgm button.tgi{display:block;width:auto;height:auto;padding:2px;border:1px solid transparent;border-radius:var(--r);background:transparent}
.dm.tgm button.tgi::before{content:none;display:none}
.dm.tgm button.tgi:hover:not(:disabled){background:var(--hov);border-color:var(--bd)}
.dm.tgm button.tgi:focus-visible{outline:2px solid var(--focus);outline-offset:1px;box-shadow:none;background:var(--hov)}
.tgi .tg-p{display:block;width:48px;height:36px;line-height:0;border:1px solid var(--bd);background:var(--nx-paper,#fff)}
.dm.tgm button.tgi svg{display:block;width:48px;height:36px}
.tgi .tg-d{stroke:var(--nx-paper-ink,#595959)}
.tgm-n{min-height:1.5em;padding:2px calc(var(--sp) * 1.75) 4px;color:var(--mut);font-size:var(--t-xs)}
/* Conditional Formatting (cf-menu.js): a menu with submenus; Data Bars, Color Scales and Icon Sets open as grids of preview tiles. */
.dm.cfm button[aria-expanded=true]{background:var(--hov)}
.dm.cfm-gal{max-height:calc(100vh - 16px);overflow-y:auto;min-width:0;padding:calc(var(--sp) * 1) 0}
.cfg{display:grid;gap:4px;justify-content:start;padding:4px calc(var(--sp) * 1.75) 6px}
.cfg[data-cols="3"]{grid-template-columns:repeat(3,auto)}
.cfg[data-cols="4"]{grid-template-columns:repeat(4,auto)}
.dm.cfm button.cfi{display:block;width:auto;height:auto;padding:3px;border:1px solid transparent;border-radius:var(--r);background:transparent}
.dm.cfm button.cfi:hover:not(:disabled){background:var(--hov);border-color:var(--bd)}
.dm.cfm button.cfi:focus-visible{outline:2px solid var(--focus);outline-offset:1px;box-shadow:none;background:var(--hov)}
.cfp{display:flex;align-items:center;justify-content:center;gap:2px;box-sizing:border-box;width:84px;height:36px;border:1px solid var(--bd);background:var(--nx-paper,#fff)}
.cfp[data-kind=bar]{flex-direction:column;align-items:flex-start;gap:3px;padding:0 4px}
.cfp[data-kind=bar] i{display:block;height:6px;background:linear-gradient(90deg,var(--c,#888),color-mix(in srgb,var(--c,#888) 15%,var(--nx-paper,#fff)))}
.cfp[data-kind=bar] i:nth-child(1){width:90%}
.cfp[data-kind=bar] i:nth-child(2){width:60%}
.cfp[data-kind=bar] i:nth-child(3){width:35%}
.dm.cfm .cfp svg{width:16px;height:16px;flex:none}
/* Shapes gallery (Home > Shapes, Insert > Shape): category headings over grids of icon tiles. */
.sgm{min-width:0;max-height:min(75vh,34rem);padding:calc(var(--sp) * 1) 0}
.sgm-h{padding:4px calc(var(--sp) * 1.75) 2px;color:var(--mut);font-size:var(--t-xs)}
.sgm-g{display:grid;grid-template-columns:repeat(9,32px);gap:2px;padding:2px calc(var(--sp) * 1.75) 6px}
.dm.sgm button.sgi{display:flex;align-items:center;justify-content:center;width:32px;height:32px;padding:3px;border:1px solid transparent;border-radius:var(--r);color:var(--acc)}
.dm.sgm button.sgi svg{width:24px;height:24px}
.dm.sgm button.sgi:hover:not(:disabled){background:var(--hov);border-color:var(--bd)}
.dm.sgm button.sgi:focus-visible{outline:2px solid var(--focus);outline-offset:1px;background:transparent;box-shadow:none}
/* Table picker (Insert > Table): a 10 x 8 grid of cells, a size label above it, "Insert Table..." below. */
.tpm{min-width:0;padding:calc(var(--sp) * 1) calc(var(--sp) * 1.75)}
.tpm-l{min-height:1.4em;padding-bottom:4px;color:var(--mut);font-size:var(--t-xs)}
.tpm-g{display:grid;grid-template-columns:repeat(10,18px);gap:2px;padding:2px;outline:none}
.tpm-g:focus-visible{outline:2px solid var(--focus);outline-offset:1px}
.tpm-c{height:18px;width:18px;box-sizing:border-box;border:1px solid var(--bd);background:var(--bg)}
.tpm-c[data-on]{border-color:var(--acc);background:var(--sel)}
.dm.tpm button.tpm-i{margin-top:6px;padding:calc(var(--sp) * 0.75) 0;border-top:1px solid var(--bd)}
/* Font list (Home > Font): Theme Fonts, Recently Used Fonts, All Fonts; each entry in its own face. */
.flm{width:260px;max-height:min(70vh,26rem);padding:calc(var(--sp) * 1) 0}
.flm-h{padding:4px calc(var(--sp) * 1.75) 2px;color:var(--mut);font-size:var(--t-xs)}
.dm.flm button.fli{display:block;padding:calc(var(--sp) * 0.75) calc(var(--sp) * 1.75);font-size:var(--t-md);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.dm.flm button.fli[data-current]::before{content:"\\2713";content:"\\2713" / "";display:inline-block;width:1.2em;margin-left:-1.2em}
.rg .col2{gap:calc(var(--sp) * 0.25);justify-content:flex-start;padding-top:1px}
.rg .r1{display:flex;align-items:center;gap:2px;min-height:26px}
/* Compact Font (PowerPoint's two rows): every formatting button is an icon; a menu button keeps only its chevron beside it and its name stays in aria-label and the tooltip. */
.rg.cmp .r1>.rb.sm,.rg.cmp .cps>.rb.sm[data-sp=main]{min-width:24px;padding:0 2px}
.rg.cmp .r1>.rb.sm.dd{min-width:0;gap:0;padding:0 2px 0 3px}
.rg.cmp .r1>.rb.sm.dd>span{display:none}
.rg.cmp .r1>.rb.dd svg:last-child{width:10px;height:10px}
.rb span{white-space:nowrap;font-size:var(--t-sm)}
.rb:hover:not(:disabled){background:var(--hov);border-color:var(--bd)}
.rb:active:not(:disabled){background:var(--press)}
.rb[aria-pressed=true]{background:var(--sel);border-color:var(--acc)}
.rb.sm.cb{gap:calc(var(--sp) * 0.75);padding:0 calc(var(--sp) * 0.75);justify-content:flex-start}
.rb .cbx{box-sizing:border-box;width:calc(var(--sp) * 1.75);height:calc(var(--sp) * 1.75);border:1px solid var(--fg);border-radius:var(--rs);background:var(--bg);flex:none}
.rb[aria-checked=true] .cbx{background:var(--acc) url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 14 14'%3E%3Cpath d='M3 7.5l2.8 2.8L11 4.5' fill='none' stroke='%23fff' stroke-width='1.8'/%3E%3C/svg%3E") center/100% no-repeat;border-color:var(--acc)}
.rb:disabled{opacity:.42;cursor:default}
.rb[hidden]{display:none}
.rd{align-self:center;min-width:44px;padding:0 calc(var(--sp) * 0.75);text-align:center;font-variant-numeric:tabular-nums;color:var(--fg);font-size:var(--t-sm)}
.rd[hidden]{display:none}
.rn{display:flex;align-items:center;gap:var(--sp);align-self:center;margin-left:auto;max-width:340px;padding:var(--sp) calc(var(--sp) * 1.5);border:1px solid var(--bd);border-radius:var(--r2);background:color-mix(in srgb,var(--acc) 6%,var(--bg));color:var(--mut);font-size:var(--t-sm);line-height:1.35}
.rn b{color:var(--fg);font-weight:600}
.rn svg{width:16px;height:16px}
.rn a{color:var(--acc);text-decoration:underline}
/* body */
.body{flex:1;display:flex;min-height:0;min-width:0;background:var(--canvas);position:relative}
.pane{flex:none;width:176px;overflow-y:auto;background:var(--tabs);border-right:1px solid var(--bd);padding:var(--sp) 0}
.pane[hidden]{display:none}
.pane button{all:unset;box-sizing:border-box;display:flex;align-items:flex-start;gap:var(--sp);width:100%;padding:calc(var(--sp) * 0.75) calc(var(--sp) * 1.25);cursor:pointer}
.pane button:hover{background:var(--hov)}
.pane button[data-sec]{flex-wrap:wrap}
.pane button[data-sec]::before{content:attr(data-sec);flex:0 0 100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:var(--t-xs);font-weight:600;color:var(--mut);padding-bottom:calc(var(--sp) * 0.5)}
.pane button .n{width:18px;text-align:right;color:var(--mut);padding-top:2px;font-variant-numeric:tabular-nums}
.pane button .th{position:relative;flex:1;min-width:0;aspect-ratio:var(--nx-slide-shape,16/9);display:grid;place-items:center;background:var(--bg);color:var(--mut);border:1px solid var(--bd);border-radius:var(--r);font-size:var(--t-xs);overflow:hidden;white-space:nowrap;box-shadow:var(--sh1)}
.pane button .th[data-live]{background:#fff}
.pane button .ph{padding:0 calc(var(--sp) * 0.75);overflow:hidden;text-overflow:ellipsis;max-width:100%}
.pane .sk{display:flex;padding:calc(var(--sp) * 0.75) calc(var(--sp) * 1.25)}.pane .sk i{flex:1;margin-left:calc(18px + var(--sp));aspect-ratio:var(--nx-slide-shape,16/9);background:var(--hov);border-radius:var(--r)}
.pane .pl{user-select:none}
.pane .pl[data-lift] button{will-change:transform;cursor:grabbing}
.pane .pl[data-lift] button{transition:transform var(--nx-dur-2,150ms) var(--nx-ease-out,cubic-bezier(.1,.9,.2,1))}
.pane .pl[data-lift] button.lifted{opacity:.4}
.ox.nx-ghost .nx-ins{position:absolute;background:var(--acc);border-radius:var(--rs);pointer-events:none}
.ox.nx-ghost .nx-badge{position:absolute;top:-6px;right:-6px;min-width:20px;height:20px;padding:0 5px;box-sizing:border-box;border-radius:var(--r2);background:var(--acc);color:var(--acf);font-size:var(--t-xs);font-weight:600;line-height:20px;text-align:center}
.ox.nx-ghost .pane{position:static!important;display:block;width:100%;padding:0;border:0;background:none;overflow:visible}
.ox.nx-ghost button{will-change:transform;cursor:grabbing;pointer-events:none;background:var(--bg);border-radius:var(--r2);box-shadow:var(--nx-elev-3,0 8px 24px rgba(0,0,0,.22));transition:none}
.ox.nx-ghost[data-settle] button{transition:transform var(--nx-dur-2,150ms) var(--nx-ease-out,cubic-bezier(.1,.9,.2,1)),box-shadow var(--nx-dur-2,150ms) var(--nx-ease-out,cubic-bezier(.1,.9,.2,1));box-shadow:none}
@media(prefers-reduced-motion:reduce){.pane .pl[data-lift] button,.ox.nx-ghost[data-settle] button{transition:none}}
.pane button[aria-current=true]{background:color-mix(in srgb,var(--acc) 12%,transparent)}
.pane button[aria-current=true] .th{outline:2px solid var(--acc);outline-offset:2px}
.pane button[aria-current=true] .n{color:var(--acc);font-weight:600}
.pane button[data-picked]{background:color-mix(in srgb,var(--acc) 12%,transparent)}
.pane button[data-picked] .th{outline:2px solid var(--acc);outline-offset:2px}
.pane button[data-picked] .n{color:var(--acc);font-weight:600}
.pane button[data-hidden] .th{opacity:.4}
.pane button[data-hidden] .n{text-decoration:line-through}
.nav-pane{flex:none;width:230px;display:flex;flex-direction:column;min-height:0;background:var(--tabs);border-right:1px solid var(--bd);overflow:hidden}
.nav-pane[hidden]{display:none}
.rev-pane{flex:none;width:260px;display:flex;flex-direction:column;min-height:0;background:var(--tabs);border-left:1px solid var(--bd);overflow:hidden}
.rev-pane[hidden]{display:none}
.rv-head{display:flex;justify-content:space-between;align-items:baseline;padding:10px 12px;border-bottom:1px solid var(--bd);font-size:var(--t-md)}
.rv-count{color:var(--mut,#667);font-size:var(--t-sm)}
.rv-list{flex:1;min-height:0;overflow-y:auto}
.rv-empty{padding:16px 12px;color:var(--mut,#667);font-size:var(--t-md);margin:0}
.rv-item{border-bottom:1px solid var(--bd)}
.rv-open{all:unset;display:block;box-sizing:border-box;width:100%;padding:8px 12px 6px;border-left:3px solid var(--rv,#999);cursor:pointer;font-size:var(--t-sm);line-height:1.35}
.rv-open:hover,.rv-open:focus-visible{background:color-mix(in srgb,var(--fg) 12%,transparent)}
.rv-who{display:block;font-weight:600}
.rv-when{display:block;color:var(--mut,#667);font-size:var(--t-xs)}
.rv-text{display:block;margin-top:2px;word-break:break-word}
.rv-actions{display:flex;gap:6px;padding:0 12px 8px 15px}
.rv-actions button{font:inherit;font-size:var(--t-sm);padding:2px 10px;border:1px solid var(--bd);border-radius:var(--r);background:transparent;color:inherit;cursor:pointer}
.rv-actions button:hover{background:color-mix(in srgb,var(--fg) 15%,transparent)}
.cm-pane{flex:none;width:300px;display:flex;flex-direction:column;min-height:0;background:var(--tabs);border-left:1px solid var(--bd);overflow:hidden}
.cm-pane[hidden]{display:none}
/* View > Gridlines: lines over the slide's overlay layer (slide px at 96 dpi, scaled with the slide), 1/6 inch apart. */
:host([data-gridlines]:not([data-slideshow])) .pptx-overlay{background-image:linear-gradient(90deg,rgba(0,0,0,.22) 1px,transparent 1px),linear-gradient(rgba(0,0,0,.22) 1px,transparent 1px),linear-gradient(90deg,rgba(0,0,0,.08) 1px,transparent 1px),linear-gradient(rgba(0,0,0,.08) 1px,transparent 1px);background-size:96px 96px,96px 96px,16px 16px,16px 16px}
.sel-pane{flex:none;width:240px;display:flex;flex-direction:column;min-height:0;background:var(--tabs);border-left:1px solid var(--bd);overflow:hidden}
.sel-pane[hidden]{display:none}
.sp-head{display:flex;align-items:baseline;gap:8px;padding:10px 12px;border-bottom:1px solid var(--bd);font-size:var(--t-md)}
.sp-gap{flex:1}
.sp-bar{display:flex;flex-wrap:wrap;gap:6px;padding:8px 12px;border-bottom:1px solid var(--bd)}
.sp-bar:empty{display:none}
.sp-z{padding:2px 8px}
.sp-list{flex:1;min-height:0;overflow-y:auto;list-style:none;margin:0;padding:4px 0}
.sp-row{display:flex;align-items:center;gap:4px;padding:0 8px 0 12px}
.sp-row.sp-on{background:color-mix(in srgb,var(--acc) 22%,transparent)}
.sp-row.sp-off .sp-name{opacity:.55}
.sp-name{all:unset;flex:1;min-width:0;padding:5px 4px;font-size:var(--t-sm);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;cursor:pointer;border-radius:var(--r)}
.sp-name:hover,.sp-name:focus-visible{background:color-mix(in srgb,var(--fg) 12%,transparent)}
.sp-eye{all:unset;display:inline-grid;place-items:center;width:24px;height:24px;cursor:pointer;border-radius:var(--r)}
.sp-eye:hover,.sp-eye:focus-visible{background:color-mix(in srgb,var(--fg) 15%,transparent)}
.sp-in{flex:1;min-width:0;font:inherit;font-size:var(--t-sm);padding:3px 4px;border:1px solid var(--acc);border-radius:var(--r);background:var(--bg);color:inherit}
.ap-row{gap:6px}
.ap-row.ap-sel{background:color-mix(in srgb,var(--acc) 10%,transparent)}
.ap-row.ap-drop{box-shadow:inset 0 2px 0 var(--acc)}
.ap-step{flex:none;width:1.4em;text-align:right;font-size:var(--t-xs);color:var(--mut,#667)}
.ap-cls{flex:none;width:8px;height:8px;border-radius:50%;background:var(--mut)}
.ap-entr{background:var(--ok)}.ap-emph{background:var(--warn)}.ap-exit{background:var(--err)}
.ap-pick{display:flex;flex-direction:column;line-height:1.25}
.ap-name{overflow:hidden;text-overflow:ellipsis}
.eq-b{width:min(560px,94vw)}
.cfd .eq-b textarea{width:100%;box-sizing:border-box;font:inherit;font-family:'Cambria Math','STIX Two Math',serif;font-size:var(--t-lg,1.1rem);padding:6px;border:1px solid var(--bd);border-radius:var(--r);background:var(--nx-surface-1,var(--bg));color:inherit;resize:vertical}
.eq-prev{min-height:3.5rem;display:grid;place-items:center;padding:8px;overflow:auto;border:1px dashed var(--bd);border-radius:var(--r);font-family:'Cambria Math','STIX Two Math',serif;font-size:1.4rem}
.eq-b h3{margin:4px 0 0;font-size:var(--t-sm);color:var(--mut)}
.eq-row{display:flex;flex-wrap:wrap;gap:3px}
.eq-row .sym{width:30px;height:30px;aspect-ratio:auto;padding:0;font-size:1rem}
.eq-st{font:inherit;font-size:var(--t-sm);padding:3px 8px;border:1px solid var(--bd);border-radius:var(--r);background:var(--nx-surface-1,var(--bg));color:inherit;cursor:pointer}
.eq-st:hover,.eq-row .sym:hover{border-color:var(--acc)}
.sa-b{width:min(760px,96vw)}
.sa-gal{display:flex;flex-wrap:wrap;gap:4px}
.sa-lay{font:inherit;font-size:var(--t-sm);padding:4px 10px;border:1px solid var(--bd);border-radius:var(--r);background:var(--nx-surface-1,var(--bg));color:inherit;cursor:pointer}
.sa-lay[aria-checked=true]{border-color:var(--acc);box-shadow:inset 0 0 0 1px var(--acc)}
.sa-main{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1.2fr);gap:10px;align-items:start}
.cfd .sa-main textarea{width:100%;box-sizing:border-box;font:inherit;padding:6px;border:1px solid var(--bd);border-radius:var(--r);background:var(--nx-surface-1,var(--bg));color:inherit;resize:vertical;tab-size:2}
.sa-prev{aspect-ratio:36/22;border:1px dashed var(--bd);border-radius:var(--r);overflow:hidden}
.eq-tip{margin:0;font-size:var(--t-xs);color:var(--mut)}
.ap-fx{font-size:var(--t-xs);color:var(--mut,#667)}
.ap-start{flex:none;max-width:96px;font:inherit;font-size:var(--t-xs);padding:1px 2px;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);color:inherit}
@container ox (max-width:560px){.sel-pane:not([hidden]){position:absolute;right:0;top:0;bottom:0;width:min(280px,100%);z-index:30;box-shadow:var(--sh)}}
.cm-head{display:flex;align-items:baseline;gap:8px;padding:10px 12px;border-bottom:1px solid var(--bd);font-size:var(--t-md)}
.cm-count{flex:1;color:var(--mut,#667);font-size:var(--t-sm)}
.cm-x{all:unset;cursor:pointer;padding:0 6px;font-size:16px;line-height:1;border-radius:var(--r)}
.cm-x:hover,.cm-x:focus-visible{background:color-mix(in srgb,var(--fg) 20%,transparent)}
.cm-lane{flex:1;min-height:0;overflow-y:auto;position:relative}
.cm-inner{position:relative}
.cm-empty{padding:16px 12px;color:var(--mut,#667);font-size:var(--t-md);margin:0}
.cm-card{position:absolute;left:8px;right:8px;box-sizing:border-box;border:1px solid var(--bd);border-left:4px solid var(--cm,#999);border-radius:var(--r2);background:var(--bg);padding:8px 10px;font-size:var(--t-sm);line-height:1.35;cursor:pointer}
.cm-card:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
.cm-card.cm-active{box-shadow:0 0 0 2px var(--cm,var(--acc))}
.cm-card.cm-done{opacity:.72}
.cm-quote{color:var(--mut,#667);font-size:var(--t-xs);border-left:2px solid var(--bd);padding-left:6px;margin-bottom:4px;word-break:break-word}
.cm-who{display:flex;gap:8px;align-items:baseline}
.cm-when{color:var(--mut,#667);font-size:var(--t-xs)}
.cm-text{margin-top:2px;white-space:pre-wrap;word-break:break-word}
.cm-reply{margin-top:8px;padding-top:6px;border-top:1px solid var(--bd)}
.cm-flag{margin-top:4px;color:var(--mut,#667);font-size:var(--t-xs)}
.cm-act{display:flex;flex-wrap:wrap;gap:6px;margin-top:6px}
.cm-b{font:inherit;font-size:var(--t-sm);padding:2px 10px;border:1px solid var(--bd);border-radius:var(--r);background:transparent;color:inherit;cursor:pointer}
.cm-b:hover,.cm-b:focus-visible{background:color-mix(in srgb,var(--fg) 15%,transparent)}
.cm-b.cm-primary{background:var(--acc);color:var(--acf);border-color:var(--acc)}
.cm-ta{box-sizing:border-box;width:100%;font:inherit;padding:6px;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);color:inherit;resize:vertical}
.cm-ed{margin-top:6px}
@container ox (max-width:560px){.cm-pane:not([hidden]){position:absolute;right:0;top:0;bottom:0;width:min(320px,100%);z-index:30;box-shadow:var(--sh)}}
.cm-flow .cm-card{position:relative;left:auto;right:auto;margin:8px;--cm:var(--acc)}
.cm-flow .cm-who{align-items:center}
.cm-flow .cm-inner>.cm-b{margin:0 12px}
.cm-av{display:inline-grid;place-items:center;min-width:22px;height:22px;padding:0 3px;box-sizing:border-box;border-radius:var(--r2);background:var(--acc);color:var(--acf);font-size:var(--t-xs);font-weight:600}
.cm-marks{position:absolute;inset:0;pointer-events:none;z-index:5;overflow:hidden}
.cm-mark{position:absolute;pointer-events:auto;transform:translateY(-100%);min-width:24px;height:22px;padding:0 4px;border:1px solid var(--acc);border-radius:var(--r) var(--r) var(--r) 0;background:var(--bg);color:var(--fg);font-family:inherit;font-size:var(--t-xs);font-weight:600;line-height:1;cursor:pointer}
.cm-mark:hover,.cm-mark:focus-visible,.cm-mark.cm-active{background:var(--acc);color:var(--acf)}
.cm-mark.cm-done{opacity:.6}
.ox[data-view=sorter] .cm-marks{display:none}
.nav-tabs{display:flex;flex:none;border-bottom:1px solid var(--bd)}
.nav-tab{all:unset;box-sizing:border-box;flex:1;padding:8px 4px;text-align:center;font-size:var(--t-sm);cursor:pointer;color:var(--mut);white-space:nowrap;border-bottom:2px solid transparent;margin-bottom:-1px}
.nav-tab:hover{color:var(--fg)}
.nav-tab[aria-selected=true]{color:var(--acc);font-weight:600;border-bottom-color:var(--acc)}
.nav-tab:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-panels{flex:1;min-height:0;display:flex;flex-direction:column;overflow:hidden}
.nav-panel{flex:1;min-height:0;overflow-y:auto;overflow-x:hidden}
.nav-panel[hidden]{display:none}
.nav-panel[hidden]{display:none}
.nav-empty{padding:16px 12px;color:var(--mut);font-size:var(--t-sm);line-height:1.5;text-align:center}
.nav-h-item{all:unset;box-sizing:border-box;display:flex;align-items:center;width:100%;padding:5px 10px;cursor:pointer;font-size:var(--t-sm);color:var(--fg);line-height:1.4}
.nav-h-item:hover{background:var(--hov)}
.nav-h-item[aria-current=true]{background:color-mix(in srgb,var(--acc) 10%,transparent);color:var(--acc);font-weight:600}
.nav-h-item:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-h-item[data-lv="0"]{font-size:var(--t-md);font-weight:600}
.nav-h-item[data-lv="1"]{padding-left:10px}
.nav-h-item[data-lv="2"]{padding-left:22px;font-size:var(--t-sm)}
.nav-h-item[data-lv="3"]{padding-left:34px;font-size:var(--t-xs);color:var(--mut)}
.nav-h-item[data-lv="3"][aria-current=true]{color:var(--acc)}
.nav-pg-item{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:8px;width:100%;padding:6px 10px;cursor:pointer;font-size:var(--t-sm);color:var(--fg)}
.nav-pg-item:hover{background:var(--hov)}
.nav-pg-item[aria-current=true]{background:color-mix(in srgb,var(--acc) 10%,transparent);font-weight:600;color:var(--acc)}
.nav-pg-item:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-pg-item .n{width:22px;text-align:right;color:var(--mut);font-variant-numeric:tabular-nums;font-size:var(--t-xs);flex:none}
.nav-pg-item[aria-current=true] .n{color:var(--acc)}
.nav-srch{padding:8px}
.nav-srch input{all:unset;box-sizing:border-box;width:100%;height:28px;padding:0 10px;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);color:var(--fg);font:var(--t-sm)/1 var(--fnt)}
.nav-srch input::placeholder{color:var(--mut)}
.nav-srch input:focus{outline:2px solid var(--acc);outline-offset:1px}
.nav-srch-row{display:flex;align-items:center;gap:4px;padding:0 8px 4px}
.nav-srch-row button{all:unset;box-sizing:border-box;display:grid;place-items:center;width:24px;height:24px;border-radius:var(--r);cursor:pointer;color:var(--mut)}
.nav-srch-row button:hover:not(:disabled){background:var(--hov);color:var(--fg)}
.nav-srch-row button:disabled{opacity:.4;cursor:default}
.nav-srch-row button:focus-visible{outline:2px solid var(--acc);outline-offset:-1px}
.nav-srch-row svg{width:16px;height:16px}
.nav-srch-st{flex:1;font-size:var(--t-xs);color:var(--mut);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.nav-res-list{padding:4px 0}
.nav-res-item{all:unset;box-sizing:border-box;display:block;width:100%;padding:5px 10px;cursor:pointer;font-size:var(--t-sm);color:var(--fg);line-height:1.4}
.nav-res-item:hover{background:var(--hov)}
.nav-res-item[aria-current=true]{background:color-mix(in srgb,var(--acc) 10%,transparent)}
.nav-res-item:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-res-item mark{background:color-mix(in srgb,var(--acc) 20%,transparent);color:inherit;border-radius:var(--rs)}
@container ox (max-width:560px){.nav-pane,.rev-pane{display:none}}
.pane .tt{display:none}
.pane button:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.prs{flex:none;width:5px;margin-left:-3px;z-index:2;cursor:col-resize;touch-action:none;background:transparent}
.prs:hover,.prs:focus-visible,.prs:active{background:var(--acc)}
.prs[hidden],.ox[data-view=sorter] .prs{display:none}
/* Slide Sorter: the thumbnail list becomes a wrapping grid over the whole canvas. */
.ox[data-view=sorter] .stage{visibility:hidden}
.ox[data-view=sorter] .pane{position:absolute;inset:0;z-index:3;display:block;width:auto;padding:calc(var(--sp) * 2) calc(var(--sp) * 2.5);background:var(--canvas);border:0;outline:0}
.ox[data-view=sorter] .pane[hidden]{display:none}
.ox[data-view=sorter] .pane h2{display:none}
.ox[data-view=sorter] .pl{display:grid;grid-template-columns:repeat(auto-fill,minmax(224px,1fr));gap:calc(var(--sp) * 1.5) calc(var(--sp) * 2);align-items:start}
.ox[data-view=sorter] .pane button{display:grid;grid-template-columns:auto minmax(0,1fr);grid-template-areas:"th th" "n tt";gap:calc(var(--sp) * 0.75) var(--sp);align-items:center;padding:var(--sp);border-radius:var(--r2);min-height:0}
.ox[data-view=sorter] .pane button .th{grid-area:th;flex:none}
.ox[data-view=sorter] .pane button .n{grid-area:n;width:auto;padding:0;text-align:left}
.ox[data-view=sorter] .pane button .tt{grid-area:tt;display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--fg);font-size:var(--t-sm)}
.ox[data-view=sorter] .pane button:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.stage{flex:1;min-width:0;min-height:0;display:flex;position:relative}
.stage>*:not(.over){flex:1;min-width:0}
.over{position:absolute;inset:0;z-index:20;display:grid;place-items:center;padding:calc(var(--sp) * 3);background:var(--canvas);overflow:auto}
.over[hidden]{display:none}
.stage>.pnt-msg{flex:none;position:absolute;left:50%;bottom:calc(var(--sp) * 3);transform:translateX(-50%);z-index:30;max-width:min(520px,90%);padding:calc(var(--sp) * 1.25) calc(var(--sp) * 2);background:var(--bg);color:var(--fg);border:1px solid var(--bd);border-radius:var(--r);box-shadow:var(--sh);font-size:var(--t-md)}
.stage>.pnt-msg[hidden]{display:none}
.drop{width:min(640px,100%);display:flex;flex-direction:column;align-items:center;gap:calc(var(--sp) * 1.25);padding:calc(var(--sp) * 5.5) calc(var(--sp) * 3) calc(var(--sp) * 4.5);text-align:center;background:var(--bg);border:1.5px dashed var(--bd);border-radius:calc(var(--r) + 8px);transition:border-color var(--d2) var(--ez),background-color var(--d2) var(--ez)}
.over[data-drag] .drop{border-color:var(--acc);background:var(--sel)}
.drop .tile{width:52px;height:52px;border-radius:calc(var(--r) + 6px);font-size:calc(var(--t-lg) * 1.5);background:var(--acc);color:var(--acf)}
.drop h1{margin:calc(var(--sp) * 1.25) 0 0;font:600 var(--t-lg)/1.3 var(--fnt)}
.drop p{margin:0;color:var(--mut);font-size:var(--t-md)}
.drop .row{display:flex;flex-wrap:wrap;gap:calc(var(--sp) * 1.25);justify-content:center;margin-top:calc(var(--sp) * 1.5)}
.btn{all:unset;box-sizing:border-box;padding:var(--sp) calc(var(--sp) * 2.25);border-radius:var(--r);border:1px solid var(--bd);background:var(--bg);font-size:var(--t-md);cursor:pointer;color:var(--fg)}
.btn:hover{background:var(--hov)}
.btn.pri{background:var(--acc);border-color:var(--acc);color:var(--acf)}
.btn.pri:hover{background:var(--acc-h)}
.drop a,.drop .lnk{all:unset;color:var(--acc);font-size:var(--t-md);text-decoration:underline;cursor:pointer;margin-top:calc(var(--sp) * 0.5)}
.drop .err{margin:0;padding:var(--sp) calc(var(--sp) * 1.5);border-radius:var(--r);background:color-mix(in srgb,var(--err) 14%,var(--bg));border:1px solid var(--err);color:var(--fg);font-size:var(--t-md);max-width:100%;overflow-wrap:anywhere}
.drop .err[hidden]{display:none}
.spin{width:28px;height:28px;border-radius:50%;border:3px solid var(--bd);border-top-color:var(--acc);animation:sp .8s linear infinite}
@keyframes sp{to{transform:rotate(360deg)}}
/* sheet tabs (xlsx) */
.shbar{display:flex;align-items:stretch;background:var(--st);border-top:1px solid var(--bd)}
.shbar[hidden]{display:none}
.ox[data-nofile] .shbar{display:none}
.ox[data-nofile] [data-status-mode]{visibility:hidden}
.sheets{flex:0 1 auto;min-width:0;display:flex;align-items:flex-end;gap:calc(var(--sp) * 0.25);padding:0 var(--sp);height:30px;overflow-x:auto;scrollbar-width:none}
.sheets::-webkit-scrollbar{display:none}
.sheets button{all:unset;box-sizing:border-box;position:relative;flex:none;padding:calc(var(--sp) * 0.625) calc(var(--sp) * 1.75) calc(var(--sp) * 0.75);font-size:var(--t-sm);cursor:pointer;color:var(--mut);white-space:nowrap;border-radius:var(--r) var(--r) 0 0}
.sheets button::after{content:"";position:absolute;left:0;right:0;bottom:0;height:3px;background:var(--tc,transparent)}
.sheets button:hover{background:var(--hov);color:var(--fg)}
.sheets button:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.sheets button[aria-current=true]{background:var(--bg);color:var(--acc);font-weight:600;box-shadow:inset 0 -2px 0 var(--acc)}
.sn{all:unset;box-sizing:border-box;flex:none;display:grid;place-items:center;width:24px;cursor:pointer;color:var(--fg)}
.sn[hidden]{display:none}
.sn:hover:not(:disabled){background:var(--hov)}
.sn:disabled{opacity:.35;cursor:default}
.sn:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.sn svg{width:16px;height:16px}
.sa{all:unset;box-sizing:border-box;flex:none;display:grid;place-items:center;width:28px;cursor:pointer;color:var(--fg)}
.sa:hover{background:var(--hov)}
.sa:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.sa svg{width:16px;height:16px;fill:none;stroke:currentColor;stroke-width:1.5;stroke-linecap:round}
.shbar{position:relative}
.vh{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0)}
.sheets button[data-drag]{opacity:.55}
.sheets button[data-ins=before]{box-shadow:inset 3px 0 0 var(--acc)}
.sheets button[data-ins=after]{box-shadow:inset -3px 0 0 var(--acc)}
.shn{position:absolute;bottom:3px;box-sizing:border-box;height:24px;padding:0 8px;font:inherit;font-size:var(--t-sm);color:var(--fg);background:var(--bg);border:1px solid var(--acc);border-radius:var(--rs);outline:none}
.shn[aria-invalid=true]{border-color:var(--err)}
.shn-err{position:absolute;bottom:32px;left:8px;max-width:320px;padding:4px 8px;font-size:var(--t-sm);color:var(--acf);background:var(--err);border-radius:var(--rs)}
.shm{position:absolute;z-index:30;min-width:150px;display:flex;flex-direction:column;padding:4px;background:var(--bg);color:var(--fg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.shm button{all:unset;box-sizing:border-box;padding:6px 10px;font-size:var(--t-sm);cursor:pointer;border-radius:var(--rs)}
.shm button:hover:not(:disabled),.shm button:focus-visible{background:var(--hov);outline:none}
.shm button:disabled{opacity:.4;cursor:default}
.shc{position:absolute;z-index:40;left:50%;bottom:48px;transform:translateX(-50%);width:min(340px,90%);display:flex;gap:8px;flex-wrap:wrap;justify-content:flex-end;padding:12px 14px;background:var(--bg);color:var(--fg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.shc p{flex:1 1 100%;margin:0 0 4px;font-size:var(--t-md)}
.shc button{all:unset;box-sizing:border-box;padding:6px 14px;font-size:var(--t-sm);cursor:pointer;border:1px solid var(--bd);border-radius:var(--r)}
.shc button:hover,.shc button:focus-visible{background:var(--hov);outline:2px solid var(--acc);outline-offset:-2px}
.shc select{flex:1 1 100%;font:inherit;font-size:var(--t-sm);padding:4px;color:var(--fg);background:var(--bg);border:1px solid var(--bd);border-radius:var(--r)}
.shc label{flex:1 1 100%;font-size:var(--t-sm)}
.shc .shc-ok{background:var(--err);border-color:var(--err);color:var(--acf)}
.shm-c{flex-flow:row wrap;width:160px;gap:4px}
.shm-c .sw{width:22px;height:22px;padding:0;border:1px solid var(--bd)}
.shm-c button:last-child{flex:1 1 100%}
/* status bar */
.sb{display:flex;align-items:center;gap:calc(var(--sp) * 1.5);height:26px;padding:0 calc(var(--sp) * 1.25);background:var(--st);border-top:1px solid var(--bd);color:var(--mut);font-size:var(--t-sm)}
.sb .grow{flex:1}
.sb [data-status-mode]{min-width:44px;font-weight:600;color:var(--fg)}
.sb .ib{all:unset;display:grid;place-items:center;width:22px;height:22px;border-radius:var(--r);cursor:pointer}
.sb .ib:hover{background:var(--hov)}
.sb svg{width:16px;height:16px}
/* custom zoom range: thin track + refined circular thumb */
.sb input[type=range]{-webkit-appearance:none;appearance:none;width:112px;height:16px;background:transparent;cursor:pointer;margin:0;flex:none}
.sb input[type=range]:focus{outline:none}
.sb input[type=range]:focus-visible{outline:2px solid var(--acc);outline-offset:3px;border-radius:var(--r)}
.sb input[type=range]::-webkit-slider-runnable-track{height:3px;border-radius:var(--rs);background:color-mix(in srgb,var(--fg) 22%,transparent)}
.sb input[type=range]::-webkit-slider-thumb{-webkit-appearance:none;width:12px;height:12px;border-radius:50%;margin-top:-4.5px;background:var(--fg);box-shadow:0 0 0 1.5px var(--st),0 1px 3px var(--shd)}
.sb input[type=range]::-moz-range-track{height:3px;border-radius:var(--rs);background:color-mix(in srgb,var(--fg) 22%,transparent);border:none}
.sb input[type=range]::-moz-range-thumb{width:12px;height:12px;border:none;border-radius:50%;background:var(--fg);box-shadow:0 0 0 1.5px var(--st),0 1px 3px var(--shd)}
@media(pointer:coarse){.sb input[type=range]{height:24px}.sb input[type=range]::-webkit-slider-thumb{width:20px;height:20px;margin-top:-8.5px}.sb input[type=range]::-moz-range-thumb{width:20px;height:20px}}
.sb .pct{min-width:40px;text-align:right;color:var(--fg);font-variant-numeric:tabular-nums}
.sb .zl{all:unset;cursor:pointer;min-width:36px;text-align:right;color:var(--fg);font-variant-numeric:tabular-nums;padding:2px calc(var(--sp) * 0.5);border-radius:var(--r);font-size:var(--t-sm)}
.sb .zl:hover{background:var(--hov)}
.sb .spst{all:unset;cursor:pointer;color:var(--fg);padding:2px 6px;border-radius:var(--rs);font-size:var(--t-sm)}
.sb .spst:hover{background:var(--hov)}
.sb .spst[hidden]{display:none}
.sb .zr{display:flex;align-items:center;gap:calc(var(--sp) * 0.5)}
.sb .ib:focus-visible,.sb .zl:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
.sb .ib[aria-pressed=true]{background:color-mix(in srgb,var(--acc) 14%,transparent);color:var(--fg)}
.sb .vb{display:inline-flex;align-items:center;gap:2px}
.sb .ib[disabled]{opacity:.5;cursor:default;pointer-events:none}
/* word count button (docx only) */
.sb .wc{all:unset;box-sizing:border-box;cursor:pointer;padding:2px calc(var(--sp) * 0.75);border-radius:var(--r);font-variant-numeric:tabular-nums;color:var(--mut)}
.sb .wc:hover{background:var(--hov);color:var(--fg)}
.sb .wc:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
.sb .nb{all:unset;box-sizing:border-box;display:inline-flex;align-items:center;gap:4px;cursor:pointer;padding:2px 6px;border-radius:var(--rs);color:var(--mut)}
.sb .nb:hover{background:var(--hov);color:var(--fg)}
.sb .nb[aria-pressed=true]{background:color-mix(in srgb,var(--acc) 14%,transparent);color:var(--fg)}
.sb .nb[disabled]{opacity:.5;cursor:default;pointer-events:none}
.sb .nb:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
/* Word Count dialog */
.wcd-trap{position:absolute;inset:0;z-index:50;display:flex;align-items:center;justify-content:center;background:var(--scrim)}
.wcd{background:var(--nx-surface-3,var(--bg));color:var(--fg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh4);padding:20px 24px;min-width:300px;max-width:380px}
.wcd-h{margin:0 0 14px;font-size:var(--t-md);font-weight:600}
.wcd-rows{display:flex;flex-direction:column;gap:4px;margin-bottom:16px}
.wcd-row{display:flex;justify-content:space-between;align-items:baseline;gap:12px}
.wcd-lbl{color:var(--mut);font-size:var(--t-sm)}
.wcd-val{font-variant-numeric:tabular-nums;font-size:var(--t-sm);font-weight:500;min-width:60px;text-align:right;color:var(--fg)}
.wcd-foot{display:flex;justify-content:flex-end}
.wcd .wcd-close{all:unset;box-sizing:border-box;cursor:pointer;padding:5px 20px;background:var(--acc);color:var(--acf);border-radius:var(--r);font-size:var(--t-md);font-weight:500}
.wcd .wcd-close:hover{background:var(--acc-h)}
.wcd .wcd-close:focus-visible{outline:2px solid var(--acf);outline-offset:-2px}
[data-sel-stats],[data-calc]{color:var(--fg);font-variant-numeric:tabular-nums;white-space:nowrap}
.rgc{display:none}
/* The search box and the state text give way first; the name then takes what is left and ends in an ellipsis. */
@container ox (max-width:820px){.tb .srch,.tb .doc i{display:none}.tb .doc{flex:1 1 0}.tb .doc h1{max-width:none}.sb input[type=range]{width:70px}.pane{width:132px}}
/* Narrow frames, where not even every group's chip fits on one row: all groups are chips and the chips wrap. Anything wider
   folds one group at a time (fit.js), as Office does. */
@container ox (max-width:720px){
.rbn{min-height:0;padding:calc(var(--sp) * 0.5) calc(var(--sp) * 0.75);gap:calc(var(--sp) * 0.5);align-items:center;flex-wrap:wrap;overflow:visible}
.rbn[hidden]{display:none}
.rg{position:relative;padding:0;border:0}
.rgc{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:calc(var(--sp) * 0.5);height:32px;padding:0 var(--sp) 0 calc(var(--sp) * 1.25);border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);font-size:var(--t-sm);white-space:nowrap;cursor:pointer;color:var(--fg)}
.rgc>svg{display:none}
.rgc .ll,.rgc .ll>span{flex-direction:row;gap:calc(var(--sp) * 0.5)}
.rgc:hover,.rg[data-open] .rgc{background:var(--hov)}
.rg[data-open] .rgc{border-color:var(--acc);background:var(--sel)}
.rgc:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
.rg .gl{display:none}
.rg .rr{display:none}
.rg[data-open] .rr{display:flex;position:fixed;z-index:40;max-width:calc(100vw - 8px);flex-wrap:wrap;padding:calc(var(--sp) * 0.75);background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.rn{display:none}
}
@media(max-height:500px){.rbn{flex-wrap:nowrap;overflow-x:auto}}
@container ox (max-width:560px){.pane{display:none}.tb .seg button{padding:calc(var(--sp) * 0.5) calc(var(--sp) * 0.75)}.tb .tile,.tb .sep{display:none}.tabs [role=tab],.tabs .file{padding:0 calc(var(--sp) * 1.25)}.tb{gap:2px;padding:0 calc(var(--sp) * 0.5)}}
/* Base motion (docs/theme.md "Motion"): fast colour transitions on controls, a medium decelerate entrance on popups.
   Entrances never set pointer-events or visibility, so an item clicked mid-animation still runs. */
@keyframes nx-in{from{opacity:0;transform:translateY(-4px)}}
.ox .rb,.ox .tabs [role=tab],.ox .tabs .file,.ox .dm button,.ox .fm button,.ox .pane button,.ox .sheets button,.ox .sn,.ox .sa,.ox .tb .ib,.ox .tb .seg button,.ox .demo a,.ox .nav-tab,.ox .nav-h-item,.ox .nav-pg-item,.ox .btn,.ox .rgc,.ox .shm button,.ox .sb .ib,.ox .sb .zl,.ox .sb .nb,.ox .sb .wc,.ox .sb .spst,.ox .cm-b,.ox .rib>.col{transition:background-color var(--d1) linear,border-color var(--d1) linear,color var(--d1) linear}
.ox .rb:active,.ox .btn:active,.ox .tb .ib:active{transition-duration:0s}
.ox .dm:not([hidden]),.ox .fm:not([hidden]),.ox .shm,.ox .rg[data-open] .rr{animation:nx-in var(--d2) var(--ez-out)}
@media(prefers-reduced-motion:reduce){.ox{--d1:.01ms;--d2:.01ms;--d3:.01ms;--d4:.01ms}.spin{animation:none}}
/* Focus rings (#771, WCAG 2.4.7/2.4.11/2.4.13): last in the sheet so they win the cascade against the
   all:unset control resets above (same specificity), 2px and >=3:1 against the fill they sit on. */
.ox :focus-visible{outline:2px solid var(--focus);outline-offset:-2px;box-shadow:inset 0 0 0 3px var(--fi)}
.ox .tb :focus-visible,.ox .tabs .file:focus-visible{outline-color:var(--tbf)}
.ox .tb :focus-visible{--fi:var(--tb)}
.ox .tabs .file:focus-visible{outline-color:var(--acf);outline-offset:-4px;--fi:var(--acc)}
.ox .tb .seg button:focus-visible{outline:2px solid var(--tbf);outline-offset:-2px}
.ox .tb .seg button[aria-pressed=true]:focus-visible{outline-color:var(--tb)}
@media(pointer:coarse){
.tb{height:52px}
.tb .ib,.tb .qat .ib{width:44px;height:44px}
.tb .qat .ib.uha{width:28px;margin-left:0}
.tb .seg button{min-height:34px;display:grid;align-items:center;padding:0 calc(var(--sp) * 1.5)}
.demo a{min-height:44px;display:inline-flex;align-items:center}
.tabs{height:44px}
.tabs [role=tab],.tabs .file{padding:0 calc(var(--sp) * 1.75)}
.rib>.col{width:44px;height:44px}
.rb.sm{min-width:44px;height:44px}
.rb.lg{min-width:56px;height:72px}
.rb.sm.wide{min-width:132px}
.rb.sm.gal{min-width:64px}
.rgc{height:44px}
.dm button,.fm button{padding:calc(var(--sp) * 1.5) calc(var(--sp) * 2)}
.btn{min-height:44px;display:inline-flex;align-items:center}
.drop a,.drop .lnk{padding:calc(var(--sp) * 1.5) calc(var(--sp) * 0.5)}
.sb{height:44px}
.sb .ib{width:44px;height:44px}
.sb .zl{min-width:48px;padding:calc(var(--sp) * 1.5) calc(var(--sp) * 0.5)}
.sb input[type=range]{height:44px}
.sheets{height:44px}
.sn{width:44px}
.sheets button{padding:calc(var(--sp) * 1.5) calc(var(--sp) * 2)}
.pane button{min-height:44px}
}
`;

/** Rules injected into the viewer's shadow root while the Office frame owns the chrome. */
export const SHADOW_CSS = `
.chrome .b,.chrome .t,.chrome .xve-ribbon,.chrome .xfb-save{display:none!important}
.chrome .xfb{background:var(--ox-bg,#fff);color:var(--ox-fg,#242424);border-bottom:1px solid var(--ox-bd,#e1dfdd);font-family:var(--ox-font,"Segoe UI",system-ui,sans-serif);font-size:var(--ox-t-sm,12px)}
.chrome .xfb-name,.chrome .xfb-actions{border-color:var(--ox-bd,#e1dfdd)}
.chrome .xfb-field{font-family:var(--ox-font,"Segoe UI",system-ui,sans-serif);font-size:var(--ox-t-md,13px)}
.chrome .xfb-caret{background:var(--ox-fg,#242424)}
.chrome .f{display:flex;gap:calc(var(--ox-sp,8px) * 0.75);padding:calc(var(--ox-sp,8px) * 0.75) calc(var(--ox-sp,8px) * 1.5);background:var(--ox-st,#f3f2f1);border-bottom:1px solid var(--ox-bd,#e1dfdd);font:var(--ox-t-sm,12px)/1.35 var(--ox-font,"Segoe UI",system-ui,sans-serif);color:var(--ox-fg,#242424)}
.chrome .f input{height:26px;padding:0 var(--ox-sp,8px);border:1px solid var(--ox-bd,#e1dfdd);border-radius:var(--ox-radius,4px);background:var(--ox-bg,#fff);color:inherit;font:inherit}
.chrome .f button{height:26px;min-width:26px;border:1px solid var(--ox-bd,#e1dfdd);border-radius:var(--ox-radius,4px);background:var(--ox-bg,#fff);color:inherit;font:inherit;cursor:pointer}
.chrome .d{max-height:7rem;font:var(--ox-t-xs,11px)/1.4 var(--ox-mono,ui-monospace,Consolas,monospace);background:var(--ox-st,#f3f2f1);color:var(--ox-fg,#242424);border-bottom:1px solid var(--ox-bd,#e1dfdd)}
.chrome{background:var(--ox-st,#f3f2f1)}
:host([data-painter]),:host([data-painter]) *{cursor:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='%23fff' stroke='%23000' stroke-width='1.4' stroke-linejoin='round'%3E%3Crect x='6' y='2' width='12' height='5' rx='1'/%3E%3Cpath d='M18 4.5h2.5v5H12v3'/%3E%3Crect x='10' y='12.5' width='4' height='9' rx='1'/%3E%3C/svg%3E") 12 21,copy!important}
:host{background:var(--ox-bg,#fff);color-scheme:light}
/* the two arrows of the formula bar, drawn as the ribbon's are instead of as a glyph; the second turns over while the bar is open */
.chrome :is(.xfb-nl,.xfb-expand)>span{display:block;box-sizing:border-box;width:7px;height:7px;margin:-4px auto 0;font-size:0;border:solid var(--nx-icon,var(--ox-fg,#242424));border-width:0 1px 1px 0;rotate:45deg}
.chrome .xfb-expand[aria-expanded=true]>span{margin-top:4px;rotate:225deg}
.v{background:var(--ox-bg,#fff)}
`;
/** Page-style formats sit on a gray canvas like Word's; slides and grids keep the document background. */
// .dve-print-pages width:fit-content lets margin:0 auto (set by WASM) center pages in the scroll host.
// Padding is divided by the CSS zoom so the desk margin stays 24px on screen at every zoom (fit-width relies on it).
// Without it, the flex container stretches to 100% and auto margins have no effect.
/** pptx: the slide is centred on the same gray desk (the Rust paint adds the margin and shadow). */
export const DESK_CSS = ":host{background:var(--ox-canvas,#e6e6e6)}.v{background:var(--ox-canvas,#e6e6e6)}canvas{visibility:hidden}";
export const CANVAS_CSS = ":host{background:var(--ox-canvas,#e6e6e6)}.v{background:var(--ox-canvas,#e6e6e6)}canvas{background:transparent!important}.dve-print-pages{width:fit-content;padding:calc(24px / var(--dve-zoom,1));box-sizing:content-box}.chrome .f{display:none!important}";
