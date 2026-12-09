// SPDX-License-Identifier: MIT
// Shared jsdom + fake-element harness for the Angular wrapper specs.
import { JSDOM } from "jsdom";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
export const contract = JSON.parse(readFileSync(join(HERE, "../../nitro-xml/wrapper-contract.json"), "utf8"));

/** `onDirtyChange` -> `nitroDirtyChange` (see docs/wrapper-contract.md). */
export const outputName = (event: string) => `nitro${event.slice(2)}`;

export function installDom(): void {
  const dom = new JSDOM("<!doctype html><html><body></body></html>", { pretendToBeVisual: true });
  const g = globalThis as Record<string, unknown>;
  for (const k of ["window", "document", "HTMLElement", "Node", "Event", "CustomEvent", "Blob", "File", "customElements", "MutationObserver"]) {
    Object.defineProperty(g, k, { value: (dom.window as unknown as Record<string, unknown>)[k], configurable: true, writable: true });
  }
}

/** A stand-in for `<nitro-xlsx>` that records calls; events are dispatched by the test. */
let calls: Array<[string, unknown?]> = [];

export function fakeLoader() {
  calls = [];
  class Fake extends HTMLElement {
    document = { tick: async () => {}, applyEdit: async (s: string) => `applied:${s}` };
    theme: unknown = null;
    readonly = true;
    dirty = false;
    async loadBuffer(_b: ArrayBuffer, name: string) { calls.push(["loadBuffer", name]); }
    async save() { return new Uint8Array([80, 75]); }
    async getSelection() { return { format: "docx" }; }
    async getContent(o: unknown) { return { schema: 1, opts: o }; }
    async getRange(a: string, o: unknown) { return { range: a, opts: o }; }
    async getNames() { return [{ name: "Revenue", ref: "Inputs!$B$2:$B$13", scope: "Workbook" }]; }
    async goTo(t: string) {
      if (t === "Nowhere") throw Object.assign(new Error("Reference isn't valid."), { code: "reference_invalid" });
      return { target: t };
    }
    async recentGoTo() { return ["Inputs!$A$1"]; }
    async goToSpecial(s: unknown) { return [JSON.stringify(s)]; }
    rev: unknown[][] = [];
    async getRevisions() { return { schema: 1, count: 0, revisions: [] }; }
    async acceptRevision(id: string) { this.rev.push(["acceptRevision", id]); }
    async rejectRevision(id: string) { this.rev.push(["rejectRevision", id]); }
    async acceptAll() { this.rev.push(["acceptAll"]); }
    async rejectAll() { this.rev.push(["rejectAll"]); }
    getPosition() { return { page: 2 }; }
    async setPosition(p: unknown) { calls.push(["setPosition", p]); }
    async reload(_b: unknown, o: unknown) { calls.push(["reload", o]); }
  }
  const define = (tag: string) => { if (!customElements.get(tag)) customElements.define(tag, class extends Fake {}); };
  const loader = {
    checkInputSize() {},
    defineNitroXlsx: () => define("nitro-xlsx"),
    defineNitroDocx: () => define("nitro-docx"),
    defineNitroPptx: () => define("nitro-pptx"),
  };
  return { calls, loader: async () => loader as never };
}

export const settle = () => new Promise((r) => setTimeout(r, 20));
