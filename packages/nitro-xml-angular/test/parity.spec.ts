// SPDX-License-Identifier: MIT
// Catches: the Angular wrapper lacking an input, output or handle method the shared
// wrapper contract (#749) requires, element events not reaching outputs inside
// NgZone, or the README drifting from the contract.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { contract, outputName, installDom, fakeLoader, settle } from "./harness.ts";

installDom();
await import("zone.js");
await import("@angular/compiler");
const { NgZone, createComponent } = await import("@angular/core");
const { createApplication } = await import("@angular/platform-browser");
const { NitroViewerComponent, NITRO_LOADER } = await import("../dist/index.js");

const HERE = dirname(fileURLToPath(import.meta.url));
const cmp = (NitroViewerComponent as any).ɵcmp;

for (const p of contract.props) {
  test(`input ${p.name} is declared`, () => assert.ok(p.name in cmp.inputs, `missing @Input() ${p.name}`));
}
for (const e of contract.events) {
  test(`output ${outputName(e.name)} is declared for ${e.name}`, () => {
    assert.ok(outputName(e.name) in cmp.outputs, `missing @Output() ${outputName(e.name)}`);
  });
}
for (const m of contract.methods) {
  test(`handle exposes ${m.name}`, () => {
    assert.ok(m.name in NitroViewerComponent.prototype, `missing ${m.name}`);
  });
}

async function mount(props: Record<string, unknown> = { file: new Uint8Array([1]), fileName: "a.xlsx" }) {
  const { calls, loader } = fakeLoader();
  const app = await createApplication({ providers: [{ provide: NITRO_LOADER, useValue: () => loader() }] });
  const ref = createComponent(NitroViewerComponent, {
    environmentInjector: app.injector,
    hostElement: document.body.appendChild(document.createElement("nitro-viewer")),
  });
  const seen: Record<string, Array<{ detail: unknown; inZone: boolean }>> = {};
  for (const e of contract.events) {
    const name = outputName(e.name);
    seen[name] = [];
    (ref.instance as any)[name].subscribe((detail: unknown) => seen[name].push({ detail, inZone: NgZone.isInAngularZone() }));
  }
  for (const [k, v] of Object.entries(props)) ref.setInput(k, v);
  ref.changeDetectorRef.detectChanges();
  await settle();
  return { ref, calls, seen, el: ref.instance.element as any, zone: app.injector.get(NgZone) };
}

test("opens the element for the file and fires nitroReady in NgZone", async () => {
  const { seen, el, calls } = await mount();
  assert.equal(el.tagName, "NITRO-XLSX");
  assert.deepEqual(calls[0], ["loadBuffer", "a.xlsx"]);
  assert.equal(seen.nitroReady.length, 1);
  assert.equal(seen.nitroReady[0].inZone, true);
});

for (const e of contract.events.filter((e: any) => e.element && e.element !== "error")) {
  test(`${e.element} reaches ${outputName(e.name)} inside NgZone`, async () => {
    const { seen, el } = await mount();
    const detail = e.name === "onChange" ? new Uint8Array([9]) : e.name === "onDirtyChange" ? { dirty: true }
      : e.name === "onHyperlink" ? { href: "https://x", text: "x" } : { readonly: false };
    // Dispatch from the root zone, as a real element event outside Angular would.
    Zone.root.run(() => el.dispatchEvent(new CustomEvent(e.element, { detail })));
    const got = seen[outputName(e.name)];
    assert.equal(got.length, 1);
    assert.equal(got[0].inZone, true, "output must emit inside NgZone");
    // onLoad and onRequestEdit carry the element (like onReady); onCommand carries the cancelable CustomEvent itself.
    const elPayload = ["onLoad", "onRequestEdit"];
    assert.equal(got[0].detail === el ? "el" : "", elPayload.includes(e.name) ? "el" : "");
    if (e.name === "onCommand") assert.deepEqual((got[0].detail as CustomEvent).detail, detail);
    else if (!elPayload.includes(e.name)) assert.deepEqual(got[0].detail, e.name === "onDirtyChange" ? true : detail);
  });
}

test("element error events and open failures reach nitroError with a code", async () => {
  const { seen, el } = await mount();
  const err = Object.assign(new Error("boom"), { code: "NITRO_LIMIT" });
  el.dispatchEvent(new CustomEvent("error", { detail: err }));
  assert.equal(seen.nitroError[0].detail, err);
  const bad = await mount({ file: new Uint8Array([1]), fileName: "a.txt" });
  assert.equal((bad.seen.nitroError[0].detail as any).code, "NITRO_UNSUPPORTED_FORMAT");
});

test("editable and theme toggle live without reopening", async () => {
  const { ref, el, calls } = await mount({ file: new Uint8Array([1]), fileName: "a.xlsx", editable: false });
  assert.equal(el.getAttribute("readonly"), "true");
  ref.setInput("editable", true);
  ref.setInput("theme", "dark");
  ref.changeDetectorRef.detectChanges();
  assert.equal(el.readonly, false);
  assert.equal(el.theme, "dark");
  assert.equal(ref.instance.element, el, "element must not be recreated");
  assert.equal(calls.filter((c) => c[0] === "loadBuffer").length, 1);
});

test("handle methods delegate to the element", async () => {
  const { ref, calls, el } = await mount();
  const h = ref.instance as any;
  assert.deepEqual(await h.save(), new Uint8Array([80, 75]));
  assert.deepEqual(await h.getSelection(), { format: "docx" });
  assert.deepEqual(await h.getContent({ limit: 5 }), { schema: 1, opts: { limit: 5 } });
  assert.deepEqual(await h.getRange("A1:B2", { formulas: true }), { range: "A1:B2", opts: { formulas: true } });
  assert.equal((await h.getRevisions()).schema, 1);
  await h.acceptRevision("7");
  await h.rejectRevision("8");
  await h.acceptAll();
  await h.rejectAll();
  assert.deepEqual(el.rev, [["acceptRevision", "7"], ["rejectRevision", "8"], ["acceptAll"], ["rejectAll"]]);
  assert.deepEqual(h.getPosition(), { page: 2 });
  await h.setPosition({ page: 3 });
  await h.reload(new Uint8Array(1), { keepPosition: true });
  assert.equal(await h.applyEdit({ a: 1 }), 'applied:{"a":1}');
  assert.deepEqual(calls.slice(1), [["setPosition", { page: 3 }], ["reload", { keepPosition: true }]]);
});

test("Go To handle methods delegate and a failing goTo rejects with the element's code", async () => {
  // Catches: a wrapper swallowing the element's reference_invalid or replacing its code
  const { ref } = await mount();
  const h = ref.instance as any;
  assert.deepEqual(await h.getNames(), [{ name: "Revenue", ref: "Inputs!$B$2:$B$13", scope: "Workbook" }]);
  assert.deepEqual(await h.goTo("Revenue"), { target: "Revenue" });
  assert.deepEqual(await h.recentGoTo(), ["Inputs!$A$1"]);
  assert.deepEqual(await h.goToSpecial({ type: "blanks" }), ['{"type":"blanks"}']);
  await assert.rejects(h.goTo("Nowhere"), { code: "reference_invalid" });
});

test("handle methods before ready throw NITRO_NOT_READY", async () => {
  const { ref, seen } = await mount({});
  assert.throws(() => (ref.instance as any).save(), { code: "NITRO_NOT_READY" });
  await assert.rejects((ref.instance as any).applyEdit("x"), { code: "NITRO_NOT_READY" });
  assert.equal(seen.nitroError.length, 2);
});

test("README documents every contract entry", () => {
  const readme = readFileSync(join(HERE, "../README.md"), "utf8");
  for (const p of contract.props) assert.ok(readme.includes(`\`${p.name}\``), `README missing input ${p.name}`);
  for (const e of contract.events) assert.ok(readme.includes(`\`${outputName(e.name)}\``), `README missing output ${outputName(e.name)}`);
  for (const m of contract.methods) assert.ok(readme.includes(`\`${m.name}\``), `README missing method ${m.name}`);
});

test("isDirty reads the element and is false before load", async () => {
  // Catches: isDirty throwing or staying stale when the document flips dirty.
  const { ref, el } = await mount();
  assert.equal((ref.instance as any).isDirty(), false);
  el.dirty = true;
  assert.equal((ref.instance as any).isDirty(), true);
  assert.equal((await mount({})).ref.instance.isDirty(), false);
});

test("slide show methods reject with unsupported_format on non-pptx and NOT_READY before load", async () => {
  // Catches: a silent no-op (or TypeError) when startSlideShow is called on an xlsx/docx element.
  const { ref } = await mount();
  await assert.rejects((ref.instance as any).startSlideShow({ from: 1 }), { code: "unsupported_format" });
  await assert.rejects((ref.instance as any).endSlideShow(), { code: "unsupported_format" });
  const pre = await mount({});
  await assert.rejects((pre.ref.instance as any).startSlideShow(), { code: "NITRO_NOT_READY" });
});

test("slide show methods delegate on a pptx element", async () => {
  const { ref, el } = await mount({ file: new Uint8Array([1]), fileName: "a.pptx" });
  const seen: unknown[] = [];
  el.startSlideShow = async (o: unknown) => { seen.push(["start", o]); };
  el.endSlideShow = async () => { seen.push(["end"]); };
  await (ref.instance as any).startSlideShow({ from: 2 });
  await (ref.instance as any).endSlideShow();
  assert.deepEqual(seen, [["start", { from: 2 }], ["end"]]);
});

test("gridlines and headings map to element attributes and toggle live", async () => {
  // Catches: the view-only gridlines/headings inputs not reaching the element, or not clearing when unset.
  const { ref, el } = await mount({ file: new Uint8Array([1]), fileName: "a.xlsx", gridlines: "hide" });
  assert.equal(el.getAttribute("gridlines"), "hide");
  assert.equal(el.hasAttribute("headings"), false);
  ref.setInput("headings", "show");
  ref.setInput("gridlines", undefined);
  ref.changeDetectorRef.detectChanges();
  assert.equal(el.getAttribute("headings"), "show");
  assert.equal(el.hasAttribute("gridlines"), false);
});

test("highlight methods reject NOT_READY before load and delegate once open", async () => {
  // Catches: highlight calls throwing a TypeError (or silently no-op) when the element is absent or lacks the method.
  const pre = (await mount({})).ref.instance as any;
  await assert.rejects(pre.setHighlights([]), { code: "NITRO_NOT_READY" });
  assert.deepEqual(pre.getHighlights(), []);
  const { ref, el } = await mount();
  el.removeHighlight = async (id: string) => id === "a";
  assert.equal(await (ref.instance as any).removeHighlight("a"), true);
});
