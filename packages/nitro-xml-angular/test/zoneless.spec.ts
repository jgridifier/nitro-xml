// SPDX-License-Identifier: MIT
// Catches: the wrapper depending on zone.js being present (zoneless apps,
// `ngZone: "noop"`), so outputs never fire or the element never opens.
import { test } from "node:test";
import assert from "node:assert/strict";
import { installDom, fakeLoader, settle } from "./harness.ts";

installDom();
await import("@angular/compiler");
const { NgZone, ɵNoopNgZone, createComponent } = await import("@angular/core");
const { createApplication } = await import("@angular/platform-browser");
const { NitroViewerComponent, NITRO_LOADER } = await import("../dist/index.js");

test("opens, emits and tears down without zone.js", async () => {
  assert.equal(typeof (globalThis as any).Zone, "undefined");
  const { calls, loader } = fakeLoader();
  const app = await createApplication({
    providers: [{ provide: NgZone, useClass: ɵNoopNgZone }, { provide: NITRO_LOADER, useValue: () => loader() }],
  });
  const ref = createComponent(NitroViewerComponent, {
    environmentInjector: app.injector,
    hostElement: document.body.appendChild(document.createElement("nitro-viewer")),
  });
  const got: unknown[] = [];
  ref.instance.nitroDirtyChange.subscribe((d: boolean) => got.push(d));
  const ready: unknown[] = [];
  ref.instance.nitroReady.subscribe((e: unknown) => ready.push(e));
  ref.setInput("file", new Uint8Array([1]));
  ref.setInput("fileName", "a.docx");
  ref.changeDetectorRef.detectChanges();
  await settle();
  const el = ref.instance.element!;
  assert.equal(el.tagName, "NITRO-DOCX");
  assert.equal(ready.length, 1);
  el.dispatchEvent(new CustomEvent("nitro-change", { detail: { dirty: true } }));
  assert.deepEqual(got, [true]);
  ref.destroy();
  assert.equal(document.querySelector("nitro-docx"), null);
  assert.equal(calls.length, 1);
});
