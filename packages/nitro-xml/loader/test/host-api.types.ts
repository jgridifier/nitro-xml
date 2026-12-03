// SPDX-License-Identifier: MIT
// Catches: #681 — the README "CSP and host-controlled hyperlinks" example did
// not type-check under strict TS: querySelector returned plain Element and
// every nitro-* listener needed a manual `as CustomEvent<...>` cast.
// Run: `npm run test:types` (tsc --noEmit, strict). Must also FAIL on the
// pre-fix types (no HTMLElementTagNameMap / HTMLElementEventMap entries).
import {
  initCore,
  defineNitroDocx,
  defineNitroXlsx,
  defineNitroPptx,
  defineNitroXml,
  type NitroDocxElement,
  type NitroXlsxElement,
  type NitroPptxElement,
  type NitroXmlElement,
  type NitroHyperlinkDetail,
  type NitroChangeDetail,
  type NitroModeDetail,
  type NitroFindDetail,
} from "nitro-xml/loader";

// README "CSP and host-controlled hyperlinks" example, verbatim (TS):
await initCore({ fontSource: false });
defineNitroDocx();
const viewer = document.querySelector("nitro-docx");
viewer?.addEventListener("nitro-hyperlink", (event) => {
  const { href, text } = event.detail;
  const preview = document.querySelector("#link-preview");
  if (preview) preview.textContent = `${text}: ${href}`;
});
await viewer?.loadUrl("/documents/report.docx");

// querySelector / createElement return the typed element class, not plain Element:
const docx: NitroDocxElement | null = document.querySelector("nitro-docx");
const xlsx: NitroXlsxElement | null = document.querySelector("nitro-xlsx");
const pptx: NitroPptxElement | null = document.querySelector("nitro-pptx");
const xml: NitroXmlElement | null = document.querySelector("nitro-xml");
const created: NitroXlsxElement = document.createElement("nitro-xlsx");
void docx;
void xlsx;
void pptx;
void xml;
void created;

// Element API is available without casts:
async function elementApi(el: NitroDocxElement): Promise<void> {
  await el.loadUrl("/documents/report.docx", {
    position: { page: 1, zoom: 100 },
  });
  const position = el.getPosition();
  await el.setPosition({ page: 2, scrollTop: 40 });
  const selection = await el.getSelection();
  if (selection?.format === "docx") {
    const text: string = selection.text;
    void text;
  }
  const dirty: boolean = el.dirty;
  void dirty;
  el.readonly = false;
  void position;
}

// Every documented nitro-* event carries its typed detail — no casts:
function listeners(el: NitroDocxElement): void {
  el.addEventListener("nitro-hyperlink", (e) => {
    const detail: NitroHyperlinkDetail = e.detail;
    const href: string = detail.href;
    const text: string = detail.text;
    void href;
    void text;
  });
  el.addEventListener("nitro-change", (e) => {
    const detail: NitroChangeDetail = e.detail;
    const dirty: boolean = detail.dirty;
    void dirty;
  });
  el.addEventListener("nitro-mode", (e) => {
    const detail: NitroModeDetail = e.detail;
    const readonly: boolean = detail.readonly;
    void readonly;
  });
  el.addEventListener("nitro-save", (e) => {
    const bytes: Uint8Array = e.detail;
    void bytes;
  });
  el.addEventListener("nitro-copy", (e) => {
    const text: string = e.detail;
    void text;
  });
  el.addEventListener("nitro-find", (e) => {
    const detail: NitroFindDetail = e.detail;
    const count: number = detail.count;
    const query: string = detail.query;
    if (detail.current) {
      const row: number = detail.current.row;
      void row;
    }
    void count;
    void query;
  });
  defineNitroXlsx();
  defineNitroPptx();
  defineNitroXml();
}
void elementApi;
void listeners;
