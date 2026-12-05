// SPDX-License-Identifier: MIT
// ?f=docx|xlsx|pptx picks the element and its sample; ?src=<url> overrides the file.
// The host-api e2e driver (scripts/e2e/host-api/host_content.py) reads window.viewer.
const FORMATS = {
  docx: { tag: "nitro-docx", define: "defineNitroDocx", sample: "../samples/notes.docx" },
  xlsx: { tag: "nitro-xlsx", define: "defineNitroXlsx", sample: "../samples/sample.xlsx" },
  pptx: { tag: "nitro-pptx", define: "defineNitroPptx", sample: "../samples/deck.pptx" },
};
const params = new URLSearchParams(location.search);
const info = FORMATS[params.get("f")] || FORMATS.docx;
const src = params.get("src") || info.sample;
window.hostChanges = [];
const loader = await import("../nitro-xml/loader/index.js");
await loader.initCore({ fontSource: false });
loader[info.define]();
const el = document.createElement(info.tag);
el.setAttribute("readonly", "false");
el.id = "viewer";
el.addEventListener("nitro-change", (e) => window.hostChanges.push(e.detail));
document.body.appendChild(el);
window.viewer = el;
const buf = await (await fetch(src)).arrayBuffer();
await el.loadBuffer(buf, src.split("/").pop());
while (typeof el.document?.whenEditReady !== "function") await new Promise((r) => setTimeout(r, 25));
await el.document.whenEditReady();
window.ready = true;
