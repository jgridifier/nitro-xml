// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/grid/styles.ts; changes listed in PROVENANCE.md.

/** Shadow-grid stylesheet adopted into <nitro-xlsx> (chrome/selection themed via `--nx-*`). */
export const GRID_CSS = `
:host{--acc:var(--nx-accent,#217346)}
.xg-root [hidden]{display:none!important}
.xg-root{position:relative;overflow:hidden;width:100%;height:100%;min-height:0;outline:none;
	background:#fff;color:#000;
	/* Unitless 1.35 matches upstream shell.css :host font — headers at 11px → 14.85px LH. */
	font:13px/1.35 "Segoe UI",Arial,sans-serif;
	-webkit-user-select:none;user-select:none;contain:strict}
.xg-scroller{position:absolute;inset:0;overflow:auto;overscroll-behavior:contain;touch-action:pan-x pan-y}
.xg-space{position:relative}
.xg-view{position:sticky;left:0;top:0;overflow:hidden;cursor:cell;touch-action:pan-x pan-y}
.xg-q,.xg-hbox{position:absolute;overflow:hidden;overflow:clip}
.xg-plane{position:absolute;left:0;top:0;will-change:transform}
.xg-cells,.xg-lines,.xg-overlay,.xg-drawings{position:absolute;left:0;top:0}
.xg-gl{position:absolute;background:var(--xg-grid-line,#e1e1e1)}
.xg-c{position:absolute;box-sizing:border-box;overflow:visible}
.xg-c[hidden],.xg-gl[hidden],.xg-hd[hidden]{display:none}
.xg-c-over{z-index:1}
.xg-t{position:absolute;top:0;bottom:0;display:flex;box-sizing:border-box;overflow:hidden;line-height:1.15}
.xg-t.xg-wrap{white-space:pre-wrap;overflow-wrap:anywhere}
.xg-t.xg-wrap>.xg-tx{display:block;width:100%}
.xg-t.xg-vert{writing-mode:vertical-rl;text-orientation:upright}
.xg-t.xg-over{background:#fff}
.xg-c[style*="background-color"]>.xg-t.xg-over,.xg-c-fill>.xg-t.xg-over{background:transparent}
.xg-tx{display:inline-block;white-space:inherit}
.xg-link{cursor:pointer}
.xg-b{position:absolute;left:-1px;top:-1px;box-sizing:border-box;pointer-events:none}
.xg-diag{position:absolute;left:0;top:0;pointer-events:none}
.xg-spark{position:absolute;left:0;top:0;pointer-events:none;overflow:hidden}
.xg-db{position:absolute;left:2px;top:2px;bottom:2px;border:1px solid;box-sizing:border-box}
.xg-ic{position:absolute;left:2px;top:50%;transform:translateY(-50%)}
.xg-spk{position:absolute;left:0;top:0;pointer-events:none}
.xg-cm{position:absolute;right:0;top:0;width:0;height:0;border-left:6px solid transparent;border-top:6px solid #d13438;z-index:2}
.xg-er{position:absolute;left:0;top:0;width:0;height:0;border-right:6px solid transparent;border-top:6px solid #107c41;z-index:2}
.xg-overlay{pointer-events:none;z-index:3}
.xg-shade{position:absolute;background:var(--xve-selection,color-mix(in srgb,var(--nx-accent,#217346) 14%,transparent))}
.xg-outline{position:absolute;box-sizing:border-box;border:2px solid var(--nx-accent,#217346)}
.xg-active{position:absolute;box-sizing:border-box;border:1px solid var(--nx-accent,#217346)}
.xg-handle{position:absolute;box-sizing:border-box;background:var(--nx-accent,#217346);border:1px solid #fff;pointer-events:auto;cursor:crosshair}
.xg-ants{position:absolute;box-sizing:border-box;--a:var(--nx-accent,#217346);
	background-image:linear-gradient(90deg,var(--a) 50%,transparent 50%),linear-gradient(90deg,var(--a) 50%,transparent 50%),linear-gradient(0deg,var(--a) 50%,transparent 50%),linear-gradient(0deg,var(--a) 50%,transparent 50%);
	background-repeat:repeat-x,repeat-x,repeat-y,repeat-y;background-size:8px 2px,8px 2px,2px 8px,2px 8px;
	background-position:0 0,0 100%,0 0,100% 0;animation:xg-ants .5s linear infinite}
@keyframes xg-ants{to{background-position:8px 0,-8px 100%,0 -8px,100% 8px}}
@media (prefers-reduced-motion:reduce){.xg-ants{animation:none}}
.xg-fill-preview{position:absolute;box-sizing:border-box;border:1px dashed var(--nx-ink-muted,#666)}
.xg-refbox{position:absolute;box-sizing:border-box;border:2px solid}
.xg-remote-layer{position:absolute;left:0;top:0;pointer-events:none;z-index:3}
.xg-remote{position:absolute;box-sizing:border-box;border:2px solid}
.xg-remote[hidden]{display:none}
.xg-remote-tag{position:absolute;left:-2px;bottom:100%;max-width:160px;padding:0 calc(var(--nx-space,8px) / 2);height:16px;line-height:16px;
	font:600 11px/16px var(--nx-font-sans,system-ui,sans-serif);color:var(--nx-accent-contrast,#fff);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;border-radius:var(--nx-radius,2px) var(--nx-radius,2px) var(--nx-radius,2px) 0}
.xg-remote[data-tag="inside"] .xg-remote-tag{bottom:auto;top:0;left:0;border-radius:0 0 var(--nx-radius,2px) 0}
.xg-hbox{background:var(--nx-bg-subtle,#f3f2f1);z-index:4}
.xg-hdr-plane{position:absolute;left:0;top:0;will-change:transform}
.xg-hd{position:absolute;box-sizing:border-box;display:flex;align-items:center;justify-content:center;
	font-family:var(--nx-font-sans,"Segoe UI",Arial,sans-serif);color:var(--nx-ink-muted,#444444);
	border-right:1px solid var(--nx-border,#d4d4d4);border-bottom:1px solid var(--nx-border,#d4d4d4);overflow:hidden;white-space:nowrap}
.xg-hdr-col .xg-hd{top:0;height:100%}
.xg-hdr-row .xg-hd{left:0;width:100%}
.xg-hd:where(.xg-hd-fz){background:var(--nx-bg-subtle,#f3f2f1)}
.xg-hd:not(.xg-hd-sel):not(.xg-hd-full):hover{background:color-mix(in srgb,var(--nx-ink,#242424) 6%,var(--nx-bg-subtle,#f3f2f1));color:var(--nx-ink,#242424)}
.xg-hdr-row .xg-hd-flt:not(.xg-hd-sel):not(.xg-hd-full){color:#0b66d0}
.xg-hd-sel{background:var(--nx-sel,#d3e9dc);color:var(--nx-accent,#217346);font-weight:600}
.xg-hdr-col .xg-hd-sel{box-shadow:inset 0 -2px 0 var(--nx-accent,#217346)}
.xg-hdr-row .xg-hd-sel{box-shadow:inset -2px 0 0 var(--nx-accent,#217346)}
.xg-hd-full{background:color-mix(in srgb,var(--nx-accent,#217346) 22%,var(--nx-bg-subtle,#f3f2f1));color:var(--nx-accent,#185c37);font-weight:600}
.xg-hdr-col .xg-hd-full{box-shadow:inset 0 -2px 0 var(--nx-accent,#217346)}
.xg-hdr-row .xg-hd-full{box-shadow:inset -2px 0 0 var(--nx-accent,#217346)}
.xg-hdr-col{cursor:s-resize}.xg-hdr-row{cursor:e-resize}
.xg-hdr-col .xg-hd,.xg-hdr-row .xg-hd{cursor:inherit}
.xg-corner{position:absolute;left:0;top:0;background:var(--nx-bg-subtle,#f3f2f1);z-index:5;box-sizing:border-box;
	border-right:1px solid var(--nx-border,#d4d4d4);border-bottom:1px solid var(--nx-border,#d4d4d4);cursor:default}
.xg-corner::after{content:"";position:absolute;right:3px;bottom:3px;border-left:9px solid transparent;border-bottom:9px solid color-mix(in srgb,var(--nx-ink-muted,#605e5c) 45%,transparent)}
.xg-freeze-h,.xg-freeze-v{position:absolute;background:var(--nx-ink-muted,#9b9b9b);z-index:6;pointer-events:none}
.xg-col-resize{cursor:col-resize!important}.xg-row-resize{cursor:row-resize!important}
.xg-resize-guide{position:absolute;z-index:8;border:0 dashed var(--nx-ink-muted,#666);pointer-events:none}
.xg-editor-host{position:absolute;z-index:7;box-sizing:border-box;opacity:0;overflow:hidden;pointer-events:none;background:#fff;color:#000;line-height:1.25}
.xg-editor-host.xg-editing{opacity:1;pointer-events:auto;overflow:visible;cursor:text;
	box-shadow:0 0 0 2px var(--nx-accent,#217346),0 2px 6px rgba(0,0,0,.25)}
.xg-editor-host .xg-field-backdrop,.xg-editor-host .xg-field-input{padding:1px 3px}
.xg-sink{position:absolute;left:0;top:0;width:1px;height:1px;opacity:0;padding:0;border:0;resize:none;overflow:hidden;pointer-events:none}
.xg-field{position:relative}
.xg-field-backdrop,.xg-field-input{margin:0;border:0;box-sizing:border-box;font:inherit;line-height:inherit;letter-spacing:inherit;
	padding:inherit;white-space:pre-wrap;overflow-wrap:anywhere;word-break:normal;tab-size:4}
.xg-field-backdrop{position:absolute;inset:0;overflow:hidden;color:inherit;pointer-events:none;visibility:hidden}
.xg-field.xg-formula .xg-field-backdrop{visibility:visible}
.xg-field-input{position:relative;display:block;width:100%;height:100%;resize:none;outline:none;background:transparent;color:inherit;overflow:hidden}
.xg-field.xg-formula .xg-field-input{color:transparent;caret-color:#000}
.xg-ref{font:inherit}
.xg-editor-host .xg-field{width:100%;height:100%}
.xg-dd{position:absolute;z-index:6;width:17px;height:17px;box-sizing:border-box;border:1px solid var(--nx-border,#c8c8c8);background:var(--nx-bg-subtle,#f3f3f3);
	display:flex;align-items:center;justify-content:center;cursor:default;pointer-events:auto}
.xg-dd::before{content:"";border-left:4px solid transparent;border-right:4px solid transparent;border-top:5px solid var(--nx-ink-muted,#444)}
.xg-dd.xg-af{padding:0;border-radius:2px;cursor:pointer}
.xg-dd.xg-af:hover,.xg-dd.xg-af[aria-expanded=true]{border-color:var(--nx-accent,#217346);background:var(--nx-bg-subtle,#e1efe6)}
.xg-dd.xg-af-on{border-color:var(--nx-accent,#217346);background:var(--nx-sel,#d3e9dc)}
.xg-dd.xg-af-on::before{width:9px;height:10px;border:0;background:var(--nx-accent,#217346);clip-path:polygon(0 0,100% 0,62% 46%,62% 100%,38% 84%,38% 46%)}
.xg-pv{pointer-events:none}
.xg-dd.xg-pv{cursor:default;background:var(--nx-bg-subtle,#f3f3f3)}
.xg-dd.xg-tb{padding:0;border-radius:2px;cursor:pointer}
.xg-dd.xg-tb:hover,.xg-dd.xg-tb[aria-expanded=true]{border-color:var(--nx-accent,#217346);background:var(--nx-bg-subtle,#e1efe6)}
.xg-pv-drill{position:absolute;z-index:6;box-sizing:border-box;display:flex;align-items:center;justify-content:center;border:1px solid #868686;background:#fff;color:#333;font:700 10px/1 Arial,sans-serif}
.xg-pv-empty{position:absolute;z-index:6;box-sizing:border-box;display:flex;align-items:center;justify-content:center;padding:12px;text-align:center;white-space:pre-line;border:1px solid var(--nx-border,#b3b3b3);background:var(--nx-bg,#fff);color:var(--nx-ink-muted,#605e5c);font:13px/1.5 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif)}
.xg-pv-drill::before{content:"+"}
.xg-pv-drill[data-pivot-drill=expanded]::before{content:"\\2212"}
.xg-popup{position:absolute;z-index:20;background:var(--nx-bg,#fff);color:var(--nx-ink,#222);
	border:1px solid var(--nx-border,#c8c8c8);box-shadow:var(--nx-shadow,0 4px 12px rgba(0,0,0,.18));font-size:13px;border-radius:var(--nx-radius,4px)}
.xg-list{max-height:220px;overflow:auto;min-width:120px;padding:2px 0;margin:0;list-style:none}
.xg-list [role=option]{padding:3px calc(var(--nx-space,8px) + 2px);cursor:default;white-space:nowrap}
.xg-list [aria-selected=true]{background:var(--nx-sel,#e1efe6)}
.xg-tip{padding:calc(var(--nx-space,8px) * .75) var(--nx-space,8px);max-width:260px;white-space:pre-wrap;background:var(--nx-bg-subtle,#fffbe6);color:var(--nx-ink,#222);pointer-events:none}
.xg-tip b{display:block;margin-bottom:2px}
.xg-alert{padding:calc(var(--nx-space,8px) * 1.5) calc(var(--nx-space,8px) * 1.75);max-width:340px}
.xg-alert h3{margin:0 0 6px;font-size:14px}
.xg-alert p{margin:0 0 10px;white-space:pre-wrap}
.xg-alert .xg-actions{display:flex;gap:calc(var(--nx-space,8px) * .75);justify-content:flex-end}
.xg-alert button{min-width:64px;padding:4px 10px;border:1px solid var(--nx-border,#c8c8c8);border-radius:var(--nx-radius,3px);background:var(--nx-bg-subtle,#f3f3f3);color:inherit;font:inherit}
.xg-alert button:first-child{background:var(--nx-accent,#217346);color:var(--nx-accent-contrast,#fff);border-color:transparent}
.xg-drawings{z-index:4}
.xg-obj{position:absolute;box-sizing:border-box;pointer-events:auto;cursor:default}
.xg-obj img,.xg-obj svg{display:block;width:100%;height:100%;pointer-events:none}
.xg-chart svg [data-chart-series],.xg-chart svg [data-chart-part]{pointer-events:auto}
.xg-obj.xg-chart{background:#fff;outline:1px solid #d9d9d9;outline-offset:-1px}
.xg-obj.xg-obj-sel{outline:1px solid #8a8a8a;outline-offset:0}
.xg-obj .xg-grip{position:absolute;width:8px;height:8px;background:#fff;border:1px solid #555;box-sizing:border-box;border-radius:50%}
.xg-slicer{display:flex;flex-direction:column;overflow:visible;background:var(--nx-slicer-bg,#fff);color:var(--nx-slicer-ink,#1f1f1f);border:1px solid var(--nx-slicer-border,#bfbfbf);border-radius:3px;user-select:none}
.xg-sl-head{display:flex;align-items:center;gap:2px;margin:6px 6px 0;border-bottom:1px solid var(--sl-line);box-sizing:border-box;cursor:move}
.xg-sl-caption{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:600;padding-left:2px}
.xg-sl-tool{flex:none;width:22px;height:22px;padding:3px;border:1px solid transparent;border-radius:3px;background:none;color:inherit;cursor:pointer}
.xg-sl-tool svg{display:block;width:100%;height:100%;pointer-events:none}
.xg-sl-tool:hover{background:var(--sl-soft)}
.xg-sl-tool[aria-pressed=true]{background:var(--sl-tint);border-color:var(--sl-line)}
.xg-sl-tool[aria-disabled=true]{opacity:.35;cursor:default;background:none}
.xg-sl-list{position:absolute;overflow-x:hidden;overflow-y:auto;outline:none;scrollbar-width:thin}
.xg-sl-list>div{position:relative}
.xg-sl-item{position:absolute;box-sizing:border-box;padding:0 6px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;border:1px solid var(--nx-slicer-border,#ccc);border-radius:2px;background:var(--nx-slicer-bg,#fff);cursor:pointer}
.xg-sl-item.xg-on{background:var(--sl-tint);border-color:var(--sl-line)}
.xg-sl-item:hover{border-color:var(--sl-accent);box-shadow:inset 0 0 0 1px var(--sl-accent)}
.xg-sl-item.xg-none{color:#8a8a8a;border-color:#e3e3e3}
.xg-sl-item.xg-none.xg-on{background:var(--sl-soft)}
.xg-sl-list:focus-visible .xg-sl-at{outline:2px solid var(--sl-accent);outline-offset:-2px}
.xg-sl-dark .xg-sl-head{background:var(--sl-accent);color:#fff;border:0;border-radius:2px;padding:0 2px}
.xg-sl-dark .xg-sl-tool:hover,.xg-sl-dark .xg-sl-tool[aria-pressed=true]{background:rgba(255,255,255,.28)}
.xg-sl-dark .xg-sl-item{background:var(--sl-soft);border-color:var(--sl-soft)}
.xg-sl-dark .xg-sl-item.xg-on{background:var(--sl-accent);border-color:var(--sl-accent);color:#fff}
.xg-sl-dark .xg-sl-item.xg-none{background:#f2f2f2;border-color:#f2f2f2;color:#8a8a8a}
.xg-sl-dark .xg-sl-item.xg-none.xg-on{background:var(--sl-tint);color:#fff}
.xg-obj-unsupported{background:repeating-linear-gradient(45deg,#f6f6f6,#f6f6f6 6px,#ececec 6px,#ececec 12px);border:1px dashed #aaa;
	font-size:11px;color:#555;display:flex;align-items:center;justify-content:center;text-align:center}
.xg-obj.xg-smartart{overflow:hidden}
.xg-obj.xg-smartart office-ui-smartart{display:block;pointer-events:none}
.xg-smartart-placeholder{background:#fafafa;border:1px dashed #aaa;font-size:11px;color:#333;padding:4px;overflow:auto}
.xg-smartart-nodes{margin:0;padding-left:16px}
.xg-smartart-nodes .xg-smartart-child{margin-left:12px}
.xg-smartart-notice{display:none;position:absolute;left:0;bottom:0;padding:1px 4px;font-size:10px;background:rgba(255,255,255,.9);color:#555;border-top-right-radius:3px}
.xg-obj-sel .xg-smartart-notice,.xg-smartart-placeholder .xg-smartart-notice{display:block}
.xg-live{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap}
`;
