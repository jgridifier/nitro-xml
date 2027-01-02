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
  type NitroRevisionKind,
  type NitroRevisions,
  type NitroDocxElement,
  type NitroXlsxElement,
  type NitroPptxElement,
  type NitroXmlElement,
  type DocxParagraphTextEdit,
  type DocumentSession,
  type DocxParagraphAlignEdit,
  type NitroHyperlinkDetail,
  type NitroChangeDetail,
  type NitroModeDetail,
  type NitroFindDetail,
  type NitroDocxContent,
  type NitroPptxContent,
  type NitroXlsxContent,
  type NitroRange,
  type NitroComment,
  type NitroCommentChangeDetail,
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
// getContent()/getRange() (#630): each element returns its own exact content type, never null;
// getRange exists on <nitro-xlsx> only.
async function hostData(d: NitroDocxElement, p: NitroPptxElement, x: NitroXlsxElement): Promise<void> {
  const doc: NitroDocxContent = await d.getContent({ offset: 0, limit: 10 });
  const first = doc.blocks[0];
  if (first.type === "table") {
    const cell: string = first.rows[0][0];
    void cell;
  }
  const slides: NitroPptxContent = await p.getContent();
  const shapeId: string = slides.slides[0].shapes[0].id;
  const sheets: NitroXlsxContent = await x.getContent();
  const used: string | null = sheets.sheets[0].usedRange;
  const range: NitroRange = await x.getRange("Sheet1!A1:B2", { formulas: true, formats: true });
  const cellValue: number | string | boolean | null = range.values[0][0];
  const next: string | undefined = range.nextRange;
  // @ts-expect-error getRange is xlsx only
  void d.getRange("A1");
  // @ts-expect-error xlsx getContent takes no paging
  void x.getContent({ limit: 1 });
  void [shapeId, used, cellValue, next];
}
// Comments (docx only): addComment takes a range or the selection, never both.
async function comments(d: NitroDocxElement, x: NitroXlsxElement): Promise<void> {
  const threads = await d.getComments();
  const first: NitroComment = threads.comments[0];
  const reply: string = first.replies[0].text;
  const made = await d.addComment({ text: "hi", range: { start: { paragraph: 0, offset: 0 }, end: { paragraph: 0, offset: 2 } } });
  await d.addComment({ text: "hi", selection: true });
  await d.replyComment(made.id, "ok");
  await d.resolveComment(made.id, false);
  await d.deleteComment(made.id);
  d.addEventListener("nitro-comment-change", (e) => {
    const detail: NitroCommentChangeDetail = e.detail;
    void detail.action;
  });
  // @ts-expect-error range and selection are exclusive
  void d.addComment({ text: "hi", selection: true, range: { start: { paragraph: 0, offset: 0 }, end: { paragraph: 0, offset: 1 } } });
  const cell = await x.addComment({ cell: "D7", text: "hi" });
  const at: string | undefined = cell?.cell;
  const row: number = (await x.getComments()).comments[0].row;
  const source: string | undefined = (await x.getPivots()).pivots[0].source;
  const pressed: boolean = (await x.getSlicers()).slicers[0].items[0].selected;
  x.addEventListener("nitro-pivot-change", (e) => {
    const sheets: number[] = e.detail.sheets;
    void sheets;
  });
  void [source, pressed];
  // @ts-expect-error a cell's comment has no text range
  void x.addComment({ text: "hi", range: { start: { paragraph: 0, offset: 0 }, end: { paragraph: 0, offset: 1 } } });
  void [at, row];
  void reply;
}
void comments;
// Tracked changes (#628): docx only, exact row type, void accept / reject.
async function revisionApi(d: NitroDocxElement, p: NitroPptxElement): Promise<void> {
  const r: NitroRevisions = await d.getRevisions();
  const row = r.revisions[0];
  const kind: NitroRevisionKind = row.kind;
  const when: string | null = row.date;
  await d.acceptRevision(row.id);
  await d.rejectRevision(row.id);
  await d.acceptAll();
  await d.rejectAll();
  // @ts-expect-error tracked changes are docx only
  void p.getRevisions();
  // @ts-expect-error ids are strings
  void d.acceptRevision(3);
  void [kind, when, r.schema === 1];
}
void revisionApi;
void hostData;
void elementApi;
void listeners;
// Extension API v1: typed registrations, context, events and the rejected shapes.
import type { NitroCommandDef, NitroExtensionContext, NitroSelectionChangeDetail } from "nitro-xml/loader";
async function extensionApi(x: NitroXlsxElement, d: NitroDocxElement): Promise<void> {
  const def: NitroCommandDef = {
    id: "acme.send-review",
    label: "Send to review",
    icon: '<svg viewBox="0 0 24 24"><path d="M4 12l16-8-6 16z"/></svg>',
    shortcut: "Mod+Alt+R",
    pressed: (ctx) => ctx.readonly,
    onClick: (ctx: NitroExtensionContext) => void ctx.element.getSelection(),
  };
  const reg = await x.registerCommand(def);
  reg.dispose();
  await x.registerContextItem({ id: "acme.quote", label: "Quote", area: ["cell", "row"], when: (c) => !!c.selection && !c.selection.collapsed, onClick() {} });
  const pane = await d.registerPane({ id: "acme.heads", title: "Headings", width: 320, render: (box) => { box.textContent = "x"; return () => {}; } });
  await pane.open();
  await d.executeCommand("home.bold");
  const st = await d.queryCommandState("home.bold");
  const on: boolean = st.pressed && st.enabled;
  const v: string | null = st.value;
  await d.configureCommands({ disable: ["home.bold"], hide: ["home.italic"] });
  const one: 1 = d.extensionApiVersion;
  d.addEventListener("nitro-selectionchange", (e) => {
    const detail: NitroSelectionChangeDetail = e.detail;
    void detail.format;
  });
  d.addEventListener("nitro-commandexecuted", (e) => void (e.detail.custom && e.detail.id.length));
  d.addEventListener("nitro-edit", (e) => void e.detail.seq);
  d.addEventListener("nitro-command", (e) => e.preventDefault());
  // @ts-expect-error a command is a button or a menu; id and label are required
  void x.registerCommand({ onClick() {} });
  // @ts-expect-error built-in ids are strings
  void d.executeCommand(3);
  // @ts-expect-error tabs other than home do not exist
  void x.registerCommand({ id: "acme.t", label: "T", tab: "insert", onClick() {} });
  void [on, v, one];
}
void extensionApi;

// Shared storage (#698): the host's own PUT, the conflict event and the merge.
async function coEditing(x: NitroXlsxElement): Promise<void> {
  await x.loadUrl("/book.xlsx", { versionTag: "\"v1\"" });
  const tag: string | null = x.versionTag;
  x.conflictPrefer = "mine";
  // @ts-expect-error only theirs or mine
  x.conflictPrefer = "newest";
  const saved = await x.saveVersion((bytes, info) =>
    fetch("/book.xlsx", { method: "PUT", body: new Blob([bytes.slice()]), headers: info.versionTag ? { "If-Match": info.versionTag } : {} }),
  );
  const next: string | null = saved.versionTag;
  await x.saveVersion(() => ({ versionTag: "\"v3\"" }));
  x.addEventListener("nitro-locked", (e) => {
    const wait: number | null = e.detail.retryAfter;
    void wait;
  });
  x.addEventListener("nitro-conflict", (e) => {
    const mine: Uint8Array = e.detail.mine;
    const stale: string | null = e.detail.versionTag;
    void [mine, stale];
  });
  x.addEventListener("nitro-merge", (e) => {
    const n: number = e.detail.conflictCount;
    void n;
  });
  const report = await x.mergeRemote(new Uint8Array(0), { versionTag: "\"v4\"", prefer: "theirs" });
  const kept: "merged" | "theirs" | "mine" = report.result;
  void [tag, next, kept];
}
void coEditing;

// Stable paragraph ids (#698): read from getContent, edit by paraId instead of position.
async function paragraphIds(d: NitroDocxElement, s: DocumentSession): Promise<void> {
  const doc = await d.getContent();
  const first = doc.blocks.find((b) => b.type === "paragraph");
  const id: string | undefined = first && first.type === "paragraph" ? first.paraId : undefined;
  const byId: DocxParagraphTextEdit = { command: "setParagraphText", paraId: id ?? "1A2B3C4D", text: "x" };
  const byIndex: DocxParagraphAlignEdit = { command: "setParagraphAlign", blockIndex: 0, align: "center" };
  // @ts-expect-error give blockIndex or paraId, not both
  const both: DocxParagraphTextEdit = { command: "setParagraphText", paraId: "1A2B3C4D", blockIndex: 0, text: "x" };
  await s.applyEdit(byId);
  const list = await d.getEditList();
  for (const e of list.edits) {
    if (e.op === "setText") void [e.was, e.formatChanged];
    if (e.op === "insert") void e.after;
  }
  void [byIndex, both];
}
void paragraphIds;

// Chrome theme typing: token keys autocomplete in all three spellings, unknown keys still pass, and the
// document-theme helpers line up with getDocumentTheme().
import { themeFromDocument, createTheme, type NitroThemeTokens, type NitroDocumentTheme as ThemeDocTheme } from "../../theme/index.js";
async function themeApi(p: NitroPptxElement) {
  p.theme = { extends: "dark", accent: "#0b6e4f", "--nx-font-sans": "Inter", fontSans: "Inter", "sp-2": "6px", "--xve-sheet-bg": "#fff" };
  const tokens: NitroThemeTokens = { accentContrast: "#fff", "surface-1": "#fff" };
  // @ts-expect-error token values are strings
  const bad: NitroThemeTokens = { accent: 3 };
  const doc = await p.getDocumentTheme();
  const asTheme: ThemeDocTheme | null = doc;
  p.theme = themeFromDocument(asTheme, { mode: "dark", radius: 6 });
  p.theme = createTheme({ accent: doc?.colors.accent1 ?? "#185abd" });
  void [tokens, bad];
}
void themeApi;

// Fonts by name: name mappings sit in `fonts`, the pickers' names in `fontNames` or setDefaultFontNames().
import { setDefaultFontNames, DEFAULT_FONT_NAMES } from "../../theme/index.js";
function fontNamesApi(d: NitroDocxElement) {
  d.fonts = [{ family: "Inter", url: "/i.woff2" }, { family: "Calibri", use: "Inter" }, { family: "Cambria", use: ["Caladea", "Georgia"] }];
  d.fontNames = ["Inter", "Arial"];
  d.fontNames = (defaults) => ["Inter", ...defaults];
  setDefaultFontNames([...DEFAULT_FONT_NAMES, "Inter"]);
  setDefaultFontNames(null);
  // @ts-expect-error a mapping names the font to use
  d.fonts = [{ family: "Calibri", use: 3 }];
}
void fontNamesApi;
