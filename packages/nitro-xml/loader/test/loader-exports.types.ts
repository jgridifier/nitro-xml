// SPDX-License-Identifier: MIT
// Catches: #531 — loader exports were typed `(...args: unknown[]) => unknown`, so a
// consumer got no IntelliSense and no compile error for a wrong argument or a misread
// return value. Run: `npm run test:types`. The @ts-expect-error lines FAIL on the old
// declarations (anything was accepted), and the typed reads fail on `unknown` returns.
import {
  Op,
  EventKind,
  applyCommandBuffer,
  cssColor,
  encodeEventBatch,
  createEventCoalescer,
  flushMeasureBatch,
  flushLayoutReadBatch,
  packLayoutReqs,
  createJournal,
  mergeDocx,
  mergePptx,
  mergeXlsx,
  applyFontSourceToHandle,
  setDefaultFontSource,
  getDefaultFontSource,
  type NitroFontSource,
} from "nitro-xml/loader";

const fill: 1 = Op.FillRect;
const keyboard: 4 = EventKind.Keyboard;

const r = applyCommandBuffer(new Uint8Array([1]), { root: null });
const applied: number = r.ops;
const err: string | undefined = r.error;
// @ts-expect-error the bytes must be a Uint8Array
applyCommandBuffer("bytes", {});

const color: string = cssColor(0xff112233);
// @ts-expect-error cssColor takes one ARGB number
cssColor("#112233");

const batch: Uint8Array = encodeEventBatch([
  { kind: 6, time_ms: 0, width: 800, height: 600, dpr: 2 },
  { kind: 4, time_ms: 1, key_id: 1, code_id: 0, type: 0, shiftKey: true },
]);
// @ts-expect-error a resize event needs width, height and dpr
encodeEventBatch([{ kind: 6, time_ms: 0 }]);

const c = createEventCoalescer((b) => void b.byteLength);
c.push({ kind: 3, time_ms: 0, x: 1, y: 2, dx: 0, dy: 10 });
const sent: Uint8Array | null = c.flushNow();
const queued: number = c.length;

const measured: number = flushMeasureBatch(
  { measureCount: 0, resolve: () => "", setMeasureResults: () => {} },
  null,
);
const read: number = flushLayoutReadBatch({ layoutCount: 0, setLayoutResults: () => {} }, new Map());
const reqs = packLayoutReqs([1], [1], [0], 3);
const firstNode: number = reqs[0].nodeId;

const j = createJournal(new Uint8Array([80, 75]));
j.append({ op: "setCellInput" });
const snap = j.snapshot();
const orig: Uint8Array = snap.originalBytes;
const rec = await j.recover({ openFresh: (b) => ({ bytes: b }), applyOps: () => {} });
if (rec.ok) {
  const bytes: Uint8Array = rec.session.bytes;
  void bytes;
}

setDefaultFontSource("page");
const fs: NitroFontSource | undefined = getDefaultFontSource();
applyFontSourceToHandle({ setFontSource: () => {} }, false);
// @ts-expect-error the handle must have setFontSource
applyFontSourceToHandle({}, false);

void [fill, keyboard, applied, err, color, batch, sent, queued, measured, read, firstNode, orig, fs];

// mergeXlsx (#698): typed report, and `prefer` only takes the two sides.
void (async () => {
  const merged = await mergeXlsx(new Uint8Array(), new ArrayBuffer(0), new Uint8Array(), { prefer: "mine" });
  const out: Uint8Array = merged.bytes;
  const conflicts: number = merged.report.conflictCount;
  const where: string | undefined = merged.report.conflicts[0]?.cell;
  void out; void conflicts; void where;
  // @ts-expect-error prefer is "theirs" or "mine"
  await mergeXlsx(new Uint8Array(), new Uint8Array(), new Uint8Array(), { prefer: "newest" });
})();

// mergeDocx (#698): Word report keyed by paragraph id, same `prefer` sides.
void (async () => {
  const merged = await mergeDocx(new Uint8Array(), new ArrayBuffer(0), new Uint8Array(), { prefer: "mine" });
  const out: Uint8Array = merged.bytes;
  const changed: number = merged.report.applied.blocksChanged;
  const id: string | null | undefined = merged.report.conflicts[0]?.paraId;
  const notes: number = merged.report.applied.notes + merged.report.applied.headers;
  const c = merged.report.conflicts[0];
  if (c?.kind === "footerChangedBothSides") { const part: string = c.part; void part; }
  if (c?.kind === "noteChangedBothSides") { const note: "footnote" | "endnote" = c.note; void note; }
  if (c?.kind === "listChangedBothSides") { const list: string | null | undefined = c.numId; void list; }
  if (c?.kind === "styleChangedBothSides") { const what: string[] | undefined = c.settings; void what; }
  const moved: number = merged.report.applied.blocksMoved + merged.report.applied.listsChanged;
  void out; void changed; void id; void notes; void moved;
  // @ts-expect-error prefer is "theirs" or "mine"
  await mergeDocx(new Uint8Array(), new Uint8Array(), new Uint8Array(), { prefer: "newest" });
})();

// mergePptx (#698): deck report keyed by slide id and shape id, same `prefer` sides.
void (async () => {
  const merged = await mergePptx(new Uint8Array(), new ArrayBuffer(0), new Uint8Array(), { prefer: "mine" });
  const out: Uint8Array = merged.bytes;
  const added: number = merged.report.applied.shapesInserted;
  const shape: number | null | undefined = merged.report.conflicts[0]?.shapeId;
  const layouts: number = merged.report.applied.layoutsChanged + merged.report.applied.shapesMoved;
  const layout: string | undefined = merged.report.conflicts[0]?.layout;
  void out; void added; void shape; void layouts; void layout;
  // @ts-expect-error prefer is "theirs" or "mine"
  await mergePptx(new Uint8Array(), new Uint8Array(), new Uint8Array(), { prefer: "newest" });
})();
