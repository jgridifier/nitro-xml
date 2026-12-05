// SPDX-License-Identifier: MIT
// Office-style frame for a Nitro viewer element: title bar, tabs, ribbon, panes, status bar.
// Chrome is themed by --nx-* tokens (docs/theme.md; presets in ../theme.js); every colour, the font, radius
// and shadow below derives from them. Document/paint canvases are never recoloured. Intentional constants:
// dirty/clean/error status colours (semantic, not brand), and `.th[data-live]` (a painted slide thumbnail:
// document surface, so it stays white under any theme).
export const CSS = `
.ox{container:ox/inline-size;position:relative;min-width:0;overflow:hidden;--acc:var(--nx-accent,#185abd);--acf:var(--nx-accent-contrast,#fff);--tb:var(--nx-titlebar,var(--acc));--tbf:var(--nx-titlebar-ink,var(--acf));--bg:var(--nx-bg,#fff);--rbn:var(--nx-bg,#fafafa);--tabs:var(--nx-bg-subtle,#f3f2f1);--fg:var(--nx-ink,#242424);--mut:var(--nx-ink-muted,#605e5c);--bd:var(--nx-border,#e1dfdd);--hov:color-mix(in srgb,var(--fg) 8%,var(--bg));--sel:var(--nx-sel,color-mix(in srgb,var(--acc) 14%,var(--bg)));--canvas:var(--nx-canvas,#e6e6e6);--ok:var(--nx-ok,#9be4b4);--xve-header-bg:var(--tabs);--xve-header-fg:var(--mut);--xve-header-line:var(--bd);--xve-header-active-bg:var(--sel);--xve-header-full-bg:color-mix(in srgb,var(--acc) 22%,var(--tabs));--xve-selection-border:var(--acc);--xve-selection:color-mix(in srgb,var(--acc) 14%,transparent);--warn:var(--nx-warn,#ffd166);--dng:var(--nx-danger,#d13438);--shd:color-mix(in srgb,var(--fg) 18%,transparent);scrollbar-color:color-mix(in srgb,var(--fg) 35%,var(--bg)) transparent;--st:var(--tabs);--ico:var(--fg);--r:var(--nx-radius,4px);--r2:calc(var(--r) + 2px);--sh:var(--nx-shadow,0 8px 24px rgba(0,0,0,.22));--fnt:var(--nx-font-sans,"Segoe UI","Segoe UI Variable Text",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif);--ox-st:var(--st);--ox-bd:var(--bd);--ox-fg:var(--fg);--ox-bg:var(--bg);--ox-canvas:var(--canvas);--ox-font:var(--fnt);
display:flex;flex-direction:column;width:100%;height:100%;min-height:0;background:var(--bg);color:var(--fg);font:12px/1.3 var(--fnt)}
.ox[data-app=pptx]{--acc:var(--nx-accent,#c43e1c)}.ox[data-app=xlsx]{--acc:var(--nx-accent,#107c41)}
.ox button{font:inherit;color:inherit}
.ox svg{width:20px;height:20px;fill:none;stroke:var(--ico);stroke-width:1.5;stroke-linecap:round;stroke-linejoin:round;flex:none}
.ox svg .a{stroke:var(--acc)}
/* title bar */
.tb{display:flex;align-items:center;gap:6px;height:40px;padding:0 8px 0 10px;background:var(--tb);color:var(--tbf)}
.tb .ib svg,.tb .ib svg .a{stroke:var(--tbf)}
.tile{display:grid;place-items:center;width:24px;height:24px;border-radius:var(--r);background:var(--tbf);color:var(--tb);font:700 14px/1 var(--fnt);flex:none}
.tb .ib{all:unset;box-sizing:border-box;display:grid;place-items:center;width:30px;height:30px;border-radius:var(--r);cursor:pointer}
.tb .ib:hover:not(:disabled){background:color-mix(in srgb,var(--tbf) 18%,transparent)}
.tb .ib:disabled{opacity:.5;cursor:default}
.tb .ib[aria-pressed=true]{background:color-mix(in srgb,var(--tbf) 28%,transparent)}
.tb .qat{display:flex;gap:1px}
.tb .qat .ib{width:28px;height:28px}
.tb .qat .ib{position:relative}
.tb .qat .ib svg{width:18px;height:18px}
.ox[data-dirty] .qat .ib:first-child::after{content:"";position:absolute;top:3px;right:3px;width:8px;height:8px;border-radius:50%;background:var(--warn);box-shadow:0 0 0 2px var(--tb)}
.tb .sep{width:1px;height:18px;background:color-mix(in srgb,var(--tbf) 35%,transparent);margin:0 4px}
.tb .doc{display:flex;align-items:baseline;gap:8px;min-width:0;font-size:13px}
.tb .doc h1{margin:0;font:inherit;font-size:13px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:26vw}
.tb .doc i{font-style:normal;font-size:12px;white-space:nowrap;opacity:.92}
.tb .doc i[data-s=dirty]::before,.tb .doc i[data-s=clean]::before{content:"";display:inline-block;width:7px;height:7px;margin-right:6px;border-radius:50%;background:var(--ok);vertical-align:1px}
.tb .doc i[data-s=dirty]::before{background:var(--warn);box-shadow:0 0 0 2px color-mix(in srgb,var(--warn) 35%,transparent)}
.tb .doc i[data-s=dirty]{font-weight:600}
.tb .doc i[data-s=ro]{padding:1px 8px;border:1px solid color-mix(in srgb,var(--tbf) 55%,transparent);border-radius:10px;font-size:11px;cursor:help}
.tb .grow{flex:1 1 0}
.tb .srch{flex:0 1 420px;position:relative;display:flex;align-items:center;margin:0 auto;width:100%}
.tb .srch svg{position:absolute;left:8px;width:16px;height:16px;stroke:var(--mut);pointer-events:none}.tb .srch svg .a{stroke:var(--mut)}
.tb .srch input{all:unset;box-sizing:border-box;width:100%;height:28px;padding:0 10px 0 30px;border-radius:var(--r);background:color-mix(in srgb,var(--bg) 94%,transparent);color:var(--fg);border:1px solid color-mix(in srgb,var(--tbf) 14%,transparent);font-size:12.5px;cursor:text}
.tb .srch input::placeholder{color:var(--mut)}
.tb .srch input:focus{background:var(--bg);outline:2px solid var(--tbf);outline-offset:1px}
.tb .seg{flex:none;display:flex;border:1px solid color-mix(in srgb,var(--tbf) 55%,transparent);border-radius:var(--r);overflow:hidden}
.tb .seg button{all:unset;box-sizing:border-box;padding:4px 10px;font-size:12px;cursor:pointer}
.tb .seg button:hover{background:color-mix(in srgb,var(--tbf) 18%,transparent)}
.tb .seg button[aria-pressed=true]{background:var(--tbf);color:var(--tb)}
.tb a{white-space:nowrap;color:inherit;text-decoration:none;font-size:12px;padding:6px 8px;border-radius:var(--r)}
.tb a:hover{background:color-mix(in srgb,var(--tbf) 18%,transparent)}
/* tabs */
.tabs{display:flex;align-items:stretch;height:36px;padding:0 8px;background:var(--tabs);border-bottom:1px solid var(--bd)}
.tabs [role=tab],.tabs .file{all:unset;box-sizing:border-box;position:relative;display:flex;align-items:center;padding:0 14px;font-size:13px;cursor:pointer;color:var(--mut)}
.tabs [role=tab]:hover{background:var(--hov);color:var(--fg)}
.tabs .file:hover{background:color-mix(in srgb,var(--acc) 88%,#000)}
.tabs [role=tab][aria-selected=true]{color:var(--acc);font-weight:600}
.tabs [role=tab][aria-selected=true]::after{content:"";position:absolute;left:0;right:0;bottom:0;height:2.5px;border-radius:2px 2px 0 0;background:var(--acc)}
.tabs .file{font-weight:600;color:var(--acf);background:var(--acc);margin-right:8px;padding:0 16px;border-radius:0;align-self:stretch}
.tabs .file[aria-expanded=true]{background:color-mix(in srgb,var(--acc) 80%,#000)}
.tabs .grow{flex:1}
/* The collapse button follows the panel in DOM (Tab goes tabs -> panel -> collapse) but is painted over the tab row. */
.rib{display:grid;grid-template-columns:minmax(0,1fr)}
.rib>.tabs,.rib>.col{grid-area:1/1}
.rib>.rbn{grid-area:2/1}
.rib>.col{all:unset;display:grid;place-items:center;width:30px;cursor:pointer;border-radius:var(--r);justify-self:end;margin-right:8px;align-self:center;height:28px}
.rib>.col:hover{background:var(--hov)}
.rib>.col svg{width:16px;height:16px}
.fm{position:absolute;z-index:30;min-width:260px;padding:4px 0;background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.fm[hidden]{display:none}
.cfd{position:absolute;z-index:40;inset:0;display:grid;place-items:start center;padding-top:72px;background:rgba(0,0,0,.25)}
.cfd-b{display:grid;gap:10px;width:min(420px,92vw);padding:16px;background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh);color:var(--fg,inherit);font-size:13px}
.cfd h2{margin:0;font-size:15px}
.cfd label{display:grid;gap:4px}
.cfd [hidden]{display:none}
.cfd select,.cfd input:not([type=checkbox]){box-sizing:border-box;width:100%;padding:6px 8px;font:inherit}
.cfd .cfd-chk{display:flex;align-items:center;gap:6px}
.cfd-h{margin:0;color:var(--mut);font-size:11.5px}
.cfd-a{display:flex;justify-content:flex-end;gap:8px}
.cfd-a button{padding:6px 16px;font:inherit;cursor:pointer}
.dm{position:absolute;z-index:30;min-width:176px;max-height:min(70vh,26rem);overflow-y:auto;padding:4px 0;background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.dm[hidden]{display:none}
.cx{position:absolute;z-index:40;min-width:200px;max-height:min(80vh,32rem);overflow-y:auto;padding:4px 0;background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.cx[hidden]{display:none}
.cx button{all:unset;box-sizing:border-box;display:block;width:100%;padding:6px 14px;font-size:12.5px;cursor:pointer}
.cx button:hover{background:var(--hov)}
.cx button:focus-visible{outline:0;background:var(--sel);box-shadow:inset 3px 0 0 var(--acc)}
.cx button[disabled]{opacity:.45;cursor:default;background:none}
.cx [role=separator]{height:1px;margin:4px 0;background:var(--bd)}
.dm button{all:unset;box-sizing:border-box;display:block;width:100%;padding:6px 14px;font-size:12.5px;cursor:pointer}
.dm button:hover{background:var(--hov)}
.dm button.sg{display:flex;align-items:center;gap:8px}
.dm button.sg svg{width:20px;height:20px;flex:none;fill:none;stroke:currentColor;stroke-width:1.6;stroke-linecap:round;stroke-linejoin:round}
.dm button.sg svg .a{stroke:var(--acc)}
.dm button[aria-checked=true]::before{content:"\\2713";display:inline-block;width:1.2em;margin-left:-1.2em}
.dm button:focus-visible{outline:0;background:var(--sel);box-shadow:inset 3px 0 0 var(--acc)}
/* file-menu card items: icon + title on row 1, description on row 2 */
.fm button{all:unset;box-sizing:border-box;display:flex;flex-wrap:wrap;align-items:center;gap:2px 12px;width:100%;padding:9px 16px;font-size:13px;cursor:pointer}
.fm button svg{flex:none;align-self:flex-start;margin-top:1px}
.fm button:hover,.fm button:focus-visible{background:var(--hov)}
.fm small{flex-basis:100%;padding-left:32px;color:var(--mut);font-size:11.5px;line-height:1.3;margin-top:1px}
/* ribbon */
.rbn{display:flex;align-items:stretch;gap:0;min-height:92px;padding:4px 8px 0;background:var(--rbn);border-bottom:1px solid var(--bd);overflow-x:auto;overflow-y:hidden;scrollbar-width:thin}
.rbn[hidden]{display:none}
.rg{display:flex;flex-direction:column;flex:none;padding:0 6px;border-right:1px solid var(--bd)}
.rg:last-child{border-right:0}
.rg[hidden]{display:none}
.rg .rr{display:flex;align-items:flex-start;gap:2px;flex:1;padding-top:2px}
.rg .gl{text-align:center;color:var(--mut);font-size:11.5px;line-height:15px;padding:3px 4px 4px;white-space:nowrap}
.rg .col2{display:flex;flex-direction:column;align-self:stretch}
.rb{all:unset;box-sizing:border-box;display:flex;align-items:center;border:1px solid transparent;border-radius:var(--r);cursor:pointer;color:var(--fg)}
.rb.lg{flex-direction:column;justify-content:flex-start;gap:3px;min-width:54px;height:66px;padding:5px 6px 2px;text-align:center}
.rb.lg svg{width:32px;height:32px;stroke-width:1.3}
.rb.sm{justify-content:center;gap:4px;min-width:26px;height:26px;padding:0 3px}
.rb.sm svg{width:18px;height:18px}
.rb.sm.wide{justify-content:space-between;width:100%;min-width:118px;padding:0 6px 0 8px;border-color:var(--bd);background:var(--bg)}
.rb.sm.wide span{flex:1;text-align:left}
.rb.sm.gal{min-width:64px;padding:0 8px;border-color:var(--bd);background:var(--bg);justify-content:flex-start}
.rb.gal span{overflow:hidden;text-overflow:ellipsis}
.rb.g-title span{font-size:15px;font-weight:300}
.rb.g-h1 span{font-size:14px;font-weight:700}
.rb.g-h2 span{font-size:13px;font-weight:700}
.rb.g-h3 span{font-size:12px;font-weight:700;font-style:italic}
.rb.dd svg:last-child{width:12px;height:12px;stroke-width:2}
.rb.dd[data-testid="ribbon-command-borders-menu"]>svg:first-child{display:none}
.rb.sm.dd{padding:0 4px 0 5px;gap:2px;min-width:auto}
.rb.sm.dd>span{font-size:11px}
.rb.dd[aria-expanded=true]{background:var(--sel);border-color:var(--acc)}
.rg .col2{gap:2px;justify-content:flex-start;padding-top:1px}
.rg .r1{display:flex;align-items:center;gap:1px;min-height:26px}
.rb span{white-space:nowrap;font-size:12px}
.rb:hover:not(:disabled){background:var(--hov);border-color:var(--bd)}
.rb:active:not(:disabled){background:color-mix(in srgb,var(--hov) 70%,var(--acc))}
.rb[aria-pressed=true]{background:var(--sel);border-color:var(--acc)}
.rb:disabled{opacity:.42;cursor:default}
.rb[hidden]{display:none}
.rd{align-self:center;min-width:44px;padding:0 6px;text-align:center;font-variant-numeric:tabular-nums;color:var(--fg);font-size:12px}
.rd[hidden]{display:none}
.rn{display:flex;align-items:center;gap:8px;align-self:center;margin-left:auto;max-width:340px;padding:8px 12px;border:1px solid var(--bd);border-radius:var(--r2);background:color-mix(in srgb,var(--acc) 6%,var(--bg));color:var(--mut);font-size:12px;line-height:1.35}
.rn b{color:var(--fg);font-weight:600}
.rn svg{width:18px;height:18px}
.rn a{color:var(--acc);text-decoration:underline}
/* body */
.body{flex:1;display:flex;min-height:0;min-width:0;background:var(--canvas);position:relative}
.pane{flex:none;width:176px;overflow-y:auto;background:var(--tabs);border-right:1px solid var(--bd);padding:8px 0}
.pane[hidden]{display:none}
.pane h2{margin:0 12px 6px;font-size:11px;font-weight:600;letter-spacing:.04em;text-transform:uppercase;color:var(--mut)}
.pane button{all:unset;box-sizing:border-box;display:flex;align-items:flex-start;gap:8px;width:100%;padding:6px 10px;cursor:pointer}
.pane button:hover{background:var(--hov)}
.pane button .n{width:18px;text-align:right;color:var(--mut);padding-top:2px;font-variant-numeric:tabular-nums}
.pane button .th{position:relative;flex:1;min-width:0;aspect-ratio:16/9;display:grid;place-items:center;background:var(--bg);color:var(--mut);border:1px solid var(--bd);border-radius:2px;font-size:11px;overflow:hidden;white-space:nowrap;box-shadow:0 1px 2px var(--shd)}
.pane button .th[data-live]{background:#fff}
.pane button .ph{padding:0 6px;overflow:hidden;text-overflow:ellipsis;max-width:100%}
.pane .pl{user-select:none}.pane button[data-drag]{opacity:.55}.pane button[data-ins=before]{box-shadow:inset 0 3px 0 var(--acc)}.pane button[data-ins=after]{box-shadow:inset 0 -3px 0 var(--acc)}
.pane button[aria-current=true]{background:color-mix(in srgb,var(--acc) 12%,transparent)}
.pane button[aria-current=true] .th{border:2px solid var(--acc)}
.pane button[aria-current=true] .n{color:var(--acc);font-weight:600}
.nav-pane{flex:none;width:230px;display:flex;flex-direction:column;min-height:0;background:var(--tabs);border-right:1px solid var(--bd);overflow:hidden}
.nav-pane[hidden]{display:none}
.rev-pane{flex:none;width:260px;display:flex;flex-direction:column;min-height:0;background:var(--tabs);border-left:1px solid var(--bd);overflow:hidden}
.rev-pane[hidden]{display:none}
.rv-head{display:flex;justify-content:space-between;align-items:baseline;padding:10px 12px;border-bottom:1px solid var(--bd);font-size:13px}
.rv-count{color:var(--mut,#667);font-size:12px}
.rv-list{flex:1;min-height:0;overflow-y:auto}
.rv-empty{padding:16px 12px;color:var(--mut,#667);font-size:13px;margin:0}
.rv-item{border-bottom:1px solid var(--bd)}
.rv-open{all:unset;display:block;box-sizing:border-box;width:100%;padding:8px 12px 6px;border-left:3px solid var(--rv,#999);cursor:pointer;font-size:12.5px;line-height:1.35}
.rv-open:hover,.rv-open:focus-visible{background:rgba(127,127,127,.12)}
.rv-who{display:block;font-weight:600}
.rv-when{display:block;color:var(--mut,#667);font-size:11.5px}
.rv-text{display:block;margin-top:2px;word-break:break-word}
.rv-actions{display:flex;gap:6px;padding:0 12px 8px 15px}
.rv-actions button{font:inherit;font-size:12px;padding:2px 10px;border:1px solid var(--bd);border-radius:4px;background:transparent;color:inherit;cursor:pointer}
.rv-actions button:hover{background:rgba(127,127,127,.15)}
.nav-tabs{display:flex;flex:none;border-bottom:1px solid var(--bd)}
.nav-tab{all:unset;box-sizing:border-box;flex:1;padding:8px 4px;text-align:center;font-size:12px;cursor:pointer;color:var(--mut);white-space:nowrap;border-bottom:2px solid transparent;margin-bottom:-1px}
.nav-tab:hover{color:var(--fg)}
.nav-tab[aria-selected=true]{color:var(--acc);font-weight:600;border-bottom-color:var(--acc)}
.nav-tab:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-panels{flex:1;min-height:0;display:flex;flex-direction:column;overflow:hidden}
.nav-panel{flex:1;min-height:0;overflow-y:auto;overflow-x:hidden}
.nav-panel[hidden]{display:none}
.nav-panel[hidden]{display:none}
.nav-empty{padding:16px 12px;color:var(--mut);font-size:12px;line-height:1.5;text-align:center}
.nav-h-item{all:unset;box-sizing:border-box;display:flex;align-items:center;width:100%;padding:5px 10px;cursor:pointer;font-size:12.5px;color:var(--fg);line-height:1.4}
.nav-h-item:hover{background:var(--hov)}
.nav-h-item[aria-current=true]{background:color-mix(in srgb,var(--acc) 10%,transparent);color:var(--acc);font-weight:600}
.nav-h-item:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-h-item[data-lv="0"]{font-size:13px;font-weight:600}
.nav-h-item[data-lv="1"]{padding-left:10px}
.nav-h-item[data-lv="2"]{padding-left:22px;font-size:12px}
.nav-h-item[data-lv="3"]{padding-left:34px;font-size:11.5px;color:var(--mut)}
.nav-h-item[data-lv="3"][aria-current=true]{color:var(--acc)}
.nav-pg-item{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:8px;width:100%;padding:6px 10px;cursor:pointer;font-size:12.5px;color:var(--fg)}
.nav-pg-item:hover{background:var(--hov)}
.nav-pg-item[aria-current=true]{background:color-mix(in srgb,var(--acc) 10%,transparent);font-weight:600;color:var(--acc)}
.nav-pg-item:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-pg-item .n{width:22px;text-align:right;color:var(--mut);font-variant-numeric:tabular-nums;font-size:11.5px;flex:none}
.nav-pg-item[aria-current=true] .n{color:var(--acc)}
.nav-srch{padding:8px}
.nav-srch input{all:unset;box-sizing:border-box;width:100%;height:28px;padding:0 10px;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);color:var(--fg);font:12.5px/1 var(--fnt)}
.nav-srch input::placeholder{color:var(--mut)}
.nav-srch input:focus{outline:2px solid var(--acc);outline-offset:1px}
.nav-srch-row{display:flex;align-items:center;gap:4px;padding:0 8px 4px}
.nav-srch-row button{all:unset;box-sizing:border-box;display:grid;place-items:center;width:24px;height:24px;border-radius:var(--r);cursor:pointer;color:var(--mut)}
.nav-srch-row button:hover:not(:disabled){background:var(--hov);color:var(--fg)}
.nav-srch-row button:disabled{opacity:.4;cursor:default}
.nav-srch-row button:focus-visible{outline:2px solid var(--acc);outline-offset:-1px}
.nav-srch-row svg{width:16px;height:16px}
.nav-srch-st{flex:1;font-size:11.5px;color:var(--mut);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.nav-res-list{padding:4px 0}
.nav-res-item{all:unset;box-sizing:border-box;display:block;width:100%;padding:5px 10px;cursor:pointer;font-size:12px;color:var(--fg);line-height:1.4}
.nav-res-item:hover{background:var(--hov)}
.nav-res-item[aria-current=true]{background:color-mix(in srgb,var(--acc) 10%,transparent)}
.nav-res-item:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.nav-res-item mark{background:color-mix(in srgb,var(--acc) 20%,transparent);color:inherit;border-radius:2px}
@container ox (max-width:560px){.nav-pane,.rev-pane{display:none}}
.pane .tt{display:none}
.pane button:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.prs{flex:none;width:5px;margin-left:-3px;z-index:2;cursor:col-resize;touch-action:none;background:transparent}
.prs:hover,.prs:focus-visible,.prs:active{background:var(--acc)}
.prs[hidden],.ox[data-view=sorter] .prs{display:none}
/* Slide Sorter: the thumbnail list becomes a wrapping grid over the whole canvas. */
.ox[data-view=sorter] .stage{visibility:hidden}
.ox[data-view=sorter] .pane{position:absolute;inset:0;z-index:3;display:block;width:auto;padding:16px 20px;background:var(--canvas);border:0;outline:0}
.ox[data-view=sorter] .pane[hidden]{display:none}
.ox[data-view=sorter] .pane h2{display:none}
.ox[data-view=sorter] .pl{display:grid;grid-template-columns:repeat(auto-fill,minmax(224px,1fr));gap:12px 16px;align-items:start}
.ox[data-view=sorter] .pane button{display:grid;grid-template-columns:auto minmax(0,1fr);grid-template-areas:"th th" "n tt";gap:6px 8px;align-items:center;padding:8px;border-radius:var(--r2);min-height:0}
.ox[data-view=sorter] .pane button .th{grid-area:th;flex:none}
.ox[data-view=sorter] .pane button .n{grid-area:n;width:auto;padding:0;text-align:left}
.ox[data-view=sorter] .pane button .tt{grid-area:tt;display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--fg);font-size:12px}
.ox[data-view=sorter] .pane button:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.ox[data-view=sorter] .pane button[data-ins=before]{box-shadow:inset 4px 0 0 var(--acc)}
.ox[data-view=sorter] .pane button[data-ins=after]{box-shadow:inset -4px 0 0 var(--acc)}
.stage{flex:1;min-width:0;min-height:0;display:flex;position:relative}
.stage>*:not(.over){flex:1;min-width:0}
.over{position:absolute;inset:0;z-index:20;display:grid;place-items:center;padding:24px;background:var(--canvas);overflow:auto}
.over[hidden]{display:none}
.drop{width:min(640px,100%);display:flex;flex-direction:column;align-items:center;gap:10px;padding:44px 24px 36px;text-align:center;background:var(--bg);border:1.5px dashed var(--bd);border-radius:12px;transition:border-color .15s,background .15s}
.over[data-drag] .drop{border-color:var(--acc);background:var(--sel)}
.drop .tile{width:52px;height:52px;border-radius:10px;font-size:28px;background:var(--acc);color:var(--acf)}
.drop h1{margin:10px 0 0;font:600 18px/1.3 inherit}
.drop p{margin:0;color:var(--mut);font-size:13px}
.drop .row{display:flex;flex-wrap:wrap;gap:10px;justify-content:center;margin-top:12px}
.btn{all:unset;box-sizing:border-box;padding:8px 18px;border-radius:var(--r);border:1px solid var(--bd);background:var(--bg);font-size:13px;cursor:pointer;color:var(--fg)}
.btn:hover{background:var(--hov)}
.btn.pri{background:var(--acc);border-color:var(--acc);color:var(--acf)}
.btn.pri:hover{background:color-mix(in srgb,var(--acc) 85%,#000)}
.drop a,.drop .lnk{all:unset;color:var(--acc);font-size:13px;text-decoration:underline;cursor:pointer;margin-top:4px}
.drop .err{margin:0;padding:8px 12px;border-radius:var(--r);background:color-mix(in srgb,var(--dng) 14%,var(--bg));border:1px solid var(--dng);color:var(--fg);font-size:13px;max-width:100%;overflow-wrap:anywhere}
.drop .err[hidden]{display:none}
.spin{width:28px;height:28px;border-radius:50%;border:3px solid var(--bd);border-top-color:var(--acc);animation:sp .8s linear infinite}
@keyframes sp{to{transform:rotate(360deg)}}
@media(prefers-reduced-motion:reduce){.spin{animation-duration:2.4s}}
/* sheet tabs (xlsx) */
.shbar{display:flex;align-items:stretch;background:var(--st);border-top:1px solid var(--bd)}
.shbar[hidden]{display:none}
.sheets{flex:1;min-width:0;display:flex;align-items:flex-end;gap:2px;padding:0 8px;height:30px;overflow-x:auto;scrollbar-width:none}
.sheets::-webkit-scrollbar{display:none}
.sheets button{all:unset;box-sizing:border-box;position:relative;flex:none;padding:5px 14px 6px;font-size:12.5px;cursor:pointer;color:var(--mut);white-space:nowrap;border-radius:var(--r) var(--r) 0 0}
.sheets button::after{content:"";position:absolute;left:0;right:0;bottom:0;height:3px;background:var(--tc,transparent)}
.sheets button:hover{background:var(--hov);color:var(--fg)}
.sheets button:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.sheets button[aria-current=true]{background:var(--bg);color:var(--acc);font-weight:600;box-shadow:inset 0 -2px 0 var(--acc)}
.sn{all:unset;box-sizing:border-box;flex:none;display:grid;place-items:center;width:24px;cursor:pointer;color:var(--fg)}
.sn[hidden]{display:none}
.sn:hover:not(:disabled){background:var(--hov)}
.sn:disabled{opacity:.35;cursor:default}
.sn:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.sn svg{width:14px;height:14px}
.sa{all:unset;box-sizing:border-box;flex:none;display:grid;place-items:center;width:28px;cursor:pointer;color:var(--fg)}
.sa:hover{background:var(--hov)}
.sa:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.sa svg{width:14px;height:14px;fill:none;stroke:currentColor;stroke-width:2;stroke-linecap:round}
.shbar{position:relative}
.vh{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0)}
.sheets button[data-drag]{opacity:.55}
.sheets button[data-ins=before]{box-shadow:inset 3px 0 0 var(--acc)}
.sheets button[data-ins=after]{box-shadow:inset -3px 0 0 var(--acc)}
.shn{position:absolute;bottom:3px;box-sizing:border-box;height:24px;padding:0 8px;font:inherit;font-size:12.5px;color:var(--fg);background:var(--bg);border:1px solid var(--acc);border-radius:3px;outline:none}
.shn[aria-invalid=true]{border-color:#c42b1c}
.shn-err{position:absolute;bottom:32px;left:8px;max-width:320px;padding:4px 8px;font-size:12px;color:#fff;background:#c42b1c;border-radius:3px}
.shm{position:absolute;z-index:30;min-width:150px;display:flex;flex-direction:column;padding:4px;background:var(--bg);color:var(--fg);border:1px solid var(--bd);border-radius:6px;box-shadow:0 6px 18px rgba(0,0,0,.25)}
.shm button{all:unset;box-sizing:border-box;padding:6px 10px;font-size:12.5px;cursor:pointer;border-radius:3px}
.shm button:hover:not(:disabled),.shm button:focus-visible{background:var(--hov);outline:none}
.shm button:disabled{opacity:.4;cursor:default}
.shc{position:absolute;z-index:40;left:50%;bottom:48px;transform:translateX(-50%);width:min(340px,90%);display:flex;gap:8px;flex-wrap:wrap;justify-content:flex-end;padding:12px 14px;background:var(--bg);color:var(--fg);border:1px solid var(--bd);border-radius:8px;box-shadow:0 8px 24px rgba(0,0,0,.3)}
.shc p{flex:1 1 100%;margin:0 0 4px;font-size:13px}
.shc button{all:unset;box-sizing:border-box;padding:6px 14px;font-size:12.5px;cursor:pointer;border:1px solid var(--bd);border-radius:4px}
.shc button:hover,.shc button:focus-visible{background:var(--hov);outline:2px solid var(--acc);outline-offset:-2px}
.shc select{flex:1 1 100%;font:inherit;font-size:12.5px;padding:4px;color:var(--fg);background:var(--bg);border:1px solid var(--bd);border-radius:4px}
.shc label{flex:1 1 100%;font-size:12.5px}
.shc .shc-ok{background:#c42b1c;border-color:#c42b1c;color:#fff}
.shm-c{flex-flow:row wrap;width:160px;gap:4px}
.shm-c .sw{width:22px;height:22px;padding:0;border:1px solid var(--bd)}
.shm-c button:last-child{flex:1 1 100%}
/* status bar */
.sb{display:flex;align-items:center;gap:12px;height:26px;padding:0 10px;background:var(--st);border-top:1px solid var(--bd);color:var(--mut);font-size:12px}
.sb .grow{flex:1}
.sb .ib{all:unset;display:grid;place-items:center;width:22px;height:22px;border-radius:3px;cursor:pointer}
.sb .ib:hover{background:var(--hov)}
.sb svg{width:14px;height:14px}
/* custom zoom range: thin track + refined circular thumb */
.sb input[type=range]{-webkit-appearance:none;appearance:none;width:112px;height:16px;background:transparent;cursor:pointer;margin:0;flex:none}
.sb input[type=range]:focus{outline:none}
.sb input[type=range]:focus-visible{outline:2px solid var(--acc);outline-offset:3px;border-radius:3px}
.sb input[type=range]::-webkit-slider-runnable-track{height:3px;border-radius:2px;background:color-mix(in srgb,var(--fg) 22%,transparent)}
.sb input[type=range]::-webkit-slider-thumb{-webkit-appearance:none;width:12px;height:12px;border-radius:50%;margin-top:-4.5px;background:var(--fg);box-shadow:0 0 0 1.5px var(--st),0 1px 3px var(--shd)}
.sb input[type=range]::-moz-range-track{height:3px;border-radius:2px;background:color-mix(in srgb,var(--fg) 22%,transparent);border:none}
.sb input[type=range]::-moz-range-thumb{width:12px;height:12px;border:none;border-radius:50%;background:var(--fg);box-shadow:0 0 0 1.5px var(--st),0 1px 3px var(--shd)}
@media(pointer:coarse){.sb input[type=range]{height:24px}.sb input[type=range]::-webkit-slider-thumb{width:20px;height:20px;margin-top:-8.5px}.sb input[type=range]::-moz-range-thumb{width:20px;height:20px}}
.sb .pct{min-width:40px;text-align:right;color:var(--fg);font-variant-numeric:tabular-nums}
.sb .zl{all:unset;cursor:pointer;min-width:36px;text-align:right;color:var(--fg);font-variant-numeric:tabular-nums;padding:2px 4px;border-radius:3px;font-size:12px}
.sb .zl:hover{background:var(--hov)}
.sb .spst{all:unset;cursor:pointer;color:var(--fg);padding:2px 6px;border-radius:3px;font-size:12px}
.sb .spst:hover{background:var(--hov)}
.sb .spst[hidden]{display:none}
.sb .zr{display:flex;align-items:center;gap:4px}
/* word count button (docx only) */
.sb .wc{all:unset;box-sizing:border-box;cursor:pointer;padding:2px 6px;border-radius:3px;font-variant-numeric:tabular-nums;color:var(--mut)}
.sb .wc:hover{background:var(--hov);color:var(--fg)}
.sb .wc:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
.sb .nb{all:unset;box-sizing:border-box;display:inline-flex;align-items:center;gap:4px;cursor:pointer;padding:2px 6px;border-radius:3px;color:var(--mut)}
.sb .nb:hover{background:var(--hov);color:var(--fg)}
.sb .nb[aria-pressed=true]{background:color-mix(in srgb,var(--acc) 14%,transparent);color:var(--fg)}
.sb .nb[disabled]{opacity:.5;cursor:default;pointer-events:none}
.sb .nb:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
/* Word Count dialog */
.wcd-trap{position:absolute;inset:0;z-index:50;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,.35)}
.wcd{background:var(--bg);color:var(--fg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh);padding:20px 24px;min-width:300px;max-width:380px}
.wcd-h{margin:0 0 14px;font-size:14px;font-weight:600}
.wcd-rows{display:flex;flex-direction:column;gap:4px;margin-bottom:16px}
.wcd-row{display:flex;justify-content:space-between;align-items:baseline;gap:12px}
.wcd-lbl{color:var(--mut);font-size:12px}
.wcd-val{font-variant-numeric:tabular-nums;font-size:12px;font-weight:500;min-width:60px;text-align:right;color:var(--fg)}
.wcd-foot{display:flex;justify-content:flex-end}
.wcd .wcd-close{all:unset;box-sizing:border-box;cursor:pointer;padding:5px 20px;background:var(--acc);color:var(--acf);border-radius:var(--r);font-size:13px;font-weight:500}
.wcd .wcd-close:hover{background:color-mix(in srgb,var(--acc) 85%,#000)}
.wcd .wcd-close:focus-visible{outline:2px solid var(--acf);outline-offset:-2px}
[data-sel-stats]{color:var(--fg);font-variant-numeric:tabular-nums;white-space:nowrap}
.rgc{display:none}
@media(max-width:820px){.tb .srch,.tb .doc i,.tb .lnks{display:none}.sb input[type=range]{width:70px}.pane{width:132px}}
/* narrow frames: ribbon groups collapse to chips that open as popups (like Office's collapsed groups) */
@container ox (max-width:900px){
.rbn{min-height:0;padding:4px 6px;gap:4px;align-items:center;flex-wrap:wrap;overflow:visible}
.rbn[hidden]{display:none}
.rg{position:relative;padding:0;border:0}
.rgc{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:4px;height:32px;padding:0 8px 0 10px;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);font-size:12px;white-space:nowrap;cursor:pointer;color:var(--fg)}
.rgc svg{width:12px;height:12px;stroke-width:2}
.rgc:hover,.rg[data-open] .rgc{background:var(--hov)}
.rg[data-open] .rgc{border-color:var(--acc);background:var(--sel)}
.rgc:focus-visible{outline:2px solid var(--acc);outline-offset:1px}
.rg .gl{display:none}
.rg .rr{display:none}
.rg[data-open] .rr{display:flex;position:fixed;z-index:40;max-width:calc(100vw - 8px);flex-wrap:wrap;padding:6px;background:var(--bg);border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.rn{display:none}
}
@media(max-height:500px){.rbn{flex-wrap:nowrap;overflow-x:auto}}
@container ox (max-width:900px){.tb .lnks{display:none}}
@container ox (max-width:560px){.pane{display:none}.tb .seg button{padding:4px 6px}.tb .tile,.tb .sep{display:none}.tb .doc h1{max-width:30vw}.tb{gap:2px;padding:0 4px}}
/* Focus rings (#771, WCAG 2.4.7/2.4.11/2.4.13): last in the sheet so they win the cascade against the
   all:unset control resets above (same specificity), 2px and >=3:1 against the fill they sit on. */
.ox :focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.ox .tb :focus-visible,.ox .tabs .file:focus-visible{outline-color:var(--tbf)}
.ox .tabs .file:focus-visible{outline-color:var(--acf);outline-offset:-4px}
.ox .tb .seg button:focus-visible{outline:2px solid var(--tbf);outline-offset:-2px}
.ox .tb .seg button[aria-pressed=true]:focus-visible{outline-color:var(--tb)}
@media(pointer:coarse){
.tb{height:52px}
.tb .ib,.tb .qat .ib{width:44px;height:44px}
.tb .seg button{min-height:34px;display:grid;align-items:center;padding:0 12px}
.tb a{padding:12px 10px}
.tabs{height:44px}
.tabs [role=tab],.tabs .file{padding:0 14px}
.rib>.col{width:44px;height:44px}
.rb.sm{min-width:44px;height:44px}
.rb.lg{min-width:56px;height:72px}
.rb.sm.wide{min-width:132px}
.rb.sm.gal{min-width:64px}
.rgc{height:44px}
.dm button,.fm button{padding:12px 16px}
.btn{min-height:44px;display:inline-flex;align-items:center}
.drop a,.drop .lnk{padding:12px 4px}
.sb{height:44px}
.sb .ib{width:44px;height:44px}
.sb .zl{min-width:48px;padding:12px 4px}
.sb input[type=range]{height:44px}
.sheets{height:44px}
.sn{width:44px}
.sheets button{padding:12px 16px}
.pane button{min-height:44px}
}
`;

/** Rules injected into the viewer's shadow root while the Office frame owns the chrome. */
export const SHADOW_CSS = `
.chrome .b,.chrome .t,.chrome .xve-ribbon,.chrome .xfb-save{display:none!important}
.chrome .xfb{background:var(--ox-bg,#fff);color:var(--ox-fg,#242424);border-bottom:1px solid var(--ox-bd,#e1dfdd)}
.chrome .f{display:flex;gap:6px;padding:6px 12px;background:var(--ox-st,#f3f2f1);border-bottom:1px solid var(--ox-bd,#e1dfdd);font:12px/1.3 var(--ox-font,"Segoe UI",system-ui,sans-serif);color:var(--ox-fg,#242424)}
.chrome .f input{height:26px;padding:0 8px;border:1px solid var(--ox-bd,#c8c6c4);border-radius:var(--ox-radius,4px);background:var(--ox-bg,#fff);color:inherit}
.chrome .f button{height:26px;min-width:26px;border:1px solid var(--ox-bd,#c8c6c4);border-radius:var(--ox-radius,4px);background:var(--ox-bg,#fff);color:inherit;cursor:pointer}
.chrome .d{max-height:7rem;font:11px/1.4 ui-monospace,Consolas,monospace;background:var(--ox-st,#f3f2f1);color:var(--ox-fg,#242424);border-bottom:1px solid var(--ox-bd,#e1dfdd)}
.chrome{background:var(--ox-st,#f3f2f1)}
:host{background:var(--ox-bg,#fff)}
.v{background:var(--ox-bg,#fff)}
`;
/** Page-style formats sit on a gray canvas like Word's; slides and grids keep the document background. */
// .dve-print-pages width:fit-content lets margin:0 auto (set by WASM) center pages in the scroll host.
// Padding is divided by the CSS zoom so the desk margin stays 24px on screen at every zoom (fit-width relies on it).
// Without it, the flex container stretches to 100% and auto margins have no effect.
/** pptx: the slide is centred on the same gray desk (the Rust paint adds the margin and shadow). */
export const DESK_CSS = ":host{background:var(--ox-canvas,#e6e6e6)}.v{background:var(--ox-canvas,#e6e6e6)}canvas{visibility:hidden}";
export const CANVAS_CSS = ":host{background:var(--ox-canvas,#e6e6e6)}.v{background:var(--ox-canvas,#e6e6e6)}canvas{background:transparent!important}.dve-print-pages{width:fit-content;padding:calc(24px / var(--dve-zoom,1));box-sizing:content-box}.chrome .f{display:none!important}";
