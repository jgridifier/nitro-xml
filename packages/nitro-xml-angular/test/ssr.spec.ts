// SPDX-License-Identifier: MIT
// Catches: window/document touched at import or during server render, which
// breaks Angular SSR/hydration builds.
import { test } from "node:test";
import assert from "node:assert/strict";

test("module imports and renders on the server without DOM globals or loading nitro-xml", async () => {
  assert.equal(typeof (globalThis as any).window, "undefined");
  assert.equal(typeof (globalThis as any).document, "undefined");
  await import("zone.js/node");
  await import("@angular/compiler");
  const { Component } = await import("@angular/core");
  const { bootstrapApplication } = await import("@angular/platform-browser");
  const { renderApplication } = await import("@angular/platform-server");
  const { NitroViewerComponent, NITRO_LOADER } = await import("../dist/index.js");
  let loads = 0;
  const Root = Component({
    selector: "app-root",
    standalone: true,
    imports: [NitroViewerComponent],
    template: `<nitro-viewer [file]="url" fileName="a.xlsx" />`,
  })(class { url = "/a.xlsx"; });
  const html = await renderApplication(
    () => bootstrapApplication(Root, { providers: [{ provide: NITRO_LOADER, useValue: () => { loads++; throw new Error("loader must not run on the server"); } }] }),
    { document: "<html><body><app-root></app-root></body></html>" },
  );
  assert.match(html, /<nitro-viewer/);
  assert.equal(loads, 0);
});
