// SPDX-License-Identifier: MIT
import { GRID_CSS } from "../xlsx-grid-css.js";
const loader = await import("../nitro-xml/loader/index.js");
await loader.initCore({ fontSource: false });
loader.defineNitroXlsx();
const params = new URLSearchParams(location.search);
const el = document.createElement("nitro-xlsx");
el.id = "viewer";
el.setAttribute("readonly", "");
document.body.appendChild(el);
const style = document.createElement("style");
style.textContent = GRID_CSS;
el.shadowRoot.appendChild(style);
const res = await fetch(params.get("src"));
if (!res.ok) throw new Error("fixture fetch failed: " + res.status);
await el.loadBuffer(await res.arrayBuffer(), "scroll.xlsx");
window.ready = true;
