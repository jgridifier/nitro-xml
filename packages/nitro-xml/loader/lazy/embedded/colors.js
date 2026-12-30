// SPDX-License-Identifier: MIT
// The colour menu for the embedded toolbar's Font color, Highlight, Shade, Fill and Outline buttons: the ribbon's own menu
// (../ribbon/color-menu.js), hung under the small toolbar. Fetched on the first press of one of them.
import { attachColorPickers } from "../ribbon/color-menu.js";
import { DOCX_SPEC } from "../ribbon/color-spec-docx.js";

const CSS = `
.nx{--acc:var(--a);--hov:var(--hv);--sel:color-mix(in srgb,var(--a) 16%,var(--bg))}
.dm{position:absolute;z-index:30;padding:var(--sp) 0;background:var(--nx-surface-2,var(--surf));border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.dm[hidden]{display:none}
.dm button{all:unset;box-sizing:border-box;display:flex;align-items:center;gap:var(--sp);width:100%;padding:calc(var(--sp) * 0.75) calc(var(--sp) * 1.75);font-size:var(--t-sm);cursor:pointer}
.dm button:hover{background:var(--hov)}
.dm button:focus-visible{background:var(--sel);box-shadow:inset 3px 0 0 var(--acc)}
.cpm-h{padding:4px calc(var(--sp) * 1.75) 2px;color:var(--mut);font-size:var(--t-xs)}
.cpm-g{display:grid;gap:2px;padding:2px calc(var(--sp) * 1.75) 6px}
.cpm-r{display:grid;grid-template-columns:repeat(10,18px);gap:2px}
.cpm button.sw{display:block;height:18px;width:18px;padding:0;border:1px solid var(--bd);border-radius:var(--r);background:var(--c)}
.cpm button.sw:hover,.cpm button.sw:focus-visible{background:var(--c);box-shadow:none;outline:2px solid var(--acc);outline-offset:1px}
.cfd{position:absolute;z-index:40;top:100%;left:50%;transform:translateX(-50%)}
.cfd-b{display:grid;gap:10px;width:min(300px,92vw);box-sizing:border-box;padding:16px;background:var(--nx-surface-3,var(--surf));border:1px solid var(--bd);border-radius:var(--r2);box-shadow:var(--sh)}
.cfd h2{margin:0;font-size:15px}
.cfd label{display:grid;gap:4px}
.cfd input{box-sizing:border-box;width:100%;padding:6px 8px;font:inherit}
.cfd-e{margin:0;min-height:1.2em;color:var(--nx-danger,#d13438);font-size:var(--t-xs)}
.cpd-prev{display:block;width:40px;height:18px;border:1px solid var(--bd)}
.cfd-a{display:flex;justify-content:flex-end;gap:8px}
.cfd-a button{padding:6px 16px;border:1px solid var(--bd);border-radius:var(--r);background:transparent;color:inherit;font:inherit;cursor:pointer}
`;

/** The menu of one toolbar. `press(button, item)` opens it for `item.pick`; a second press closes it. */
export function attachColors(host, bar, sync) {
  const style = document.createElement("style");
  style.textContent = CSS;
  bar.append(style);
  return attachColorPickers({
    root: bar,
    spec: bar.dataset.fmt === "docx" ? DOCX_SPEC : undefined,
    act: (op, arg) => host.shellAction(op, arg),
    ch: () => host._ch,
    testId: (x) => x.c,
    refocus: () => (host._v || host).focus({ preventScroll: true }),
    fail: (e) => host._emitError(e),
    sync,
  });
}
