// SPDX-License-Identifier: MIT
// Catches: `mode="full"` showing the plain grey toolbar instead of the Office ribbon (#603), and a frame that leaks out of its
// element: keys typed in the ribbon moving the document, listeners left on the page, a second frame, demo-only entries.
// The real office-frame.js and ribbon/index.js run on a small DOM (shadow-dom.mjs); size and paint are checked in a browser
// by tests/interaction/full-editor.mjs.
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { page } from "./shadow-dom.mjs";

let p = page();
const { watchFrame } = await import("../lazy/office-frame.js");
const { offFrame, scopeEvents } = await import("../lazy/frame-scope.js");
const { mountOffice } = await import("../lazy/ribbon/index.js");
const { setMode } = await import("../lazy/embedded/index.js");
const { applyTheme } = await import("../lazy/theme.js");

beforeEach(() => {
  p = page();
});
afterEach(() => {
  for (const el of p.doc.body.children) el._officeFrame?.destroy();
});

/** What element.js and shell-bind.js give the frame: the shadow root, its parts, the error path. */
function viewer(attrs = {}, { format = "xlsx", readonly = false, parent = p.doc.body } = {}) {
  const el = p.doc.createElement("nitro-" + format);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
  const sr = el.attachShadow({ mode: "open" });
  sr.innerHTML = '<style></style><div class="chrome"></div><div class="v"><canvas></canvas><div class="dom"></div></div><div class="msg" hidden></div>';
  Object.assign(el, {
    _s: sr, _ch: sr.querySelector(".chrome"), _v: sr.querySelector(".v"), _r: sr.querySelector(".dom"), _readonly: readonly, _d: null,
    errors: [], actions: [],
    _emitError(e) {
      this.errors.push(e);
    },
    async shellAction(op, arg) {
      this.actions.push([op, arg]);
      return op === "host-undo-history" ? { undo: [], redo: [] } : {};
    },
  });
  scopeEvents(sr);
  parent.append(el);
  return el;
}
const open = async (attrs, opts) => {
  const el = viewer({ mode: "full", ...attrs }, opts);
  await watchFrame(el);
  await p.flush();
  assert.deepEqual(el.errors, []);
  return el;
};
const frame = (el) => el._officeFrame?.root ?? null;
const tabs = (el) => frame(el).querySelectorAll("[role=tablist] [role=tab][data-t]").map((t) => t.textContent);

test("mode=full: the ribbon is inside the element and its document keeps its place", async () => {
  // Catches: the frame wrapped around the element (React removes a node its parent no longer has), or `el.shadowRoot` queries and ::part losing the document's nodes.
  for (const format of ["xlsx", "docx", "pptx"]) {
    const el = await open({}, { format });
    assert.ok(tabs(el).includes("Home") && tabs(el).includes("Insert"), `${format}: ${tabs(el)}`);
    assert.equal(el.parentNode, p.doc.body);
    assert.equal(el.childNodes.length, 0, "no light DOM of ours in the host's element");
    assert.equal(el.shadowRoot.querySelector(".dom"), el._r);
    assert.equal(el._v.assignedSlot.closest(".stage"), frame(el).querySelector(".stage"));
    assert.equal(p.doc.querySelectorAll(".ox").length, 0, "nothing of the frame in the page");
  }
  assert.equal(p.doc.deepFocus, null, "drawing the frame took the focus (#567)");
});

test("a host's frame has no demo entries", async () => {
  // Catches: the demo's Full / Embedded switch, samples, Close and theme switch showing in a customer's page, dead or broken.
  const el = await open();
  for (const s of ["[data-mode]", "[data-f=sample]", "[data-f=close]", "[data-q=theme]", "[data-d=sample]", ".demo", "a[href]"]) assert.equal(frame(el).querySelector(s), null, s);
  assert.ok(frame(el).querySelector("[data-f=open]") && frame(el).querySelector("[data-f=save]"));
  const viewOnly = await open({}, { readonly: true });
  assert.equal(frame(viewOnly).querySelector("a[href]"), null, "the read-only note links to the demo");
});

test("no frame without mode=full, with toolbar=plain, or inside a host's own frame", async () => {
  // Catches: an element that never asked for the ribbon getting it, an opt-out that does nothing, and two frames around one element.
  for (const attrs of [{}, { mode: "embedded" }, { mode: "view" }, { mode: "full", toolbar: "plain" }]) {
    const el = viewer(attrs);
    await watchFrame(el);
    await p.flush();
    assert.equal(el._officeFrame, undefined, JSON.stringify(attrs));
    assert.ok(!el._frameChrome);
  }
  const el = await open();
  const container = p.doc.createElement("div");
  p.doc.body.append(container);
  const ui = mountOffice({ container, el, format: "xlsx", mode: "full", edit: true, onFile() {}, onMode() {} });
  await watchFrame(el); // the connect that moving the element caused
  await p.flush();
  assert.equal(el._officeFrame, null);
  assert.equal(el.shadowRoot.querySelector(".nx-frame"), null);
  assert.equal(el._ch.parentNode, el.shadowRoot);
  assert.equal(el.closest(".ox"), ui.root);
  ui.destroy();
});

test("in a frame the host mounted, the document's keys reach it", async () => {
  // Catches: every key typed in the demo (or any page that calls mountOffice) dropped, because its events pass the host's
  // frame on the way out and were taken for the ribbon's own.
  const container = p.doc.createElement("div");
  p.doc.body.append(container);
  for (const format of ["xlsx", "docx", "pptx"]) {
    const el = viewer({}, { format });
    const got = [];
    const ui = mountOffice({ container, el, format, mode: "full", edit: true, onFile() {}, onMode() {} });
    el.shadowRoot.addEventListener("keydown", (e) => got.push(e.key));
    el.addEventListener("keydown", offFrame((e) => got.push(`${e.key} on the element`)));
    p.key(el._v, "a");
    assert.deepEqual(got, ["a", "a on the element"], format);
    ui.destroy();
  }
});

test("mode and toolbar can change at any time, and nothing stays behind", async () => {
  // Catches: the document's nodes lost with the frame, the engine left without a ribbon of its own, and listeners of a dead frame on the page.
  const before = p.listeners();
  const el = await open();
  assert.ok(p.listeners() > before);
  el.setAttribute("toolbar", "plain");
  await p.flush();
  assert.equal(el._officeFrame, null);
  assert.deepEqual([el._ch, el._v, el._r.parentNode].map((n) => n.parentNode), [el.shadowRoot, el.shadowRoot, el.shadowRoot]);
  assert.equal(el.shadowRoot.querySelectorAll("style").length, 1, "styles of the frame are left in the element");
  assert.equal(el._frameChrome, false);
  assert.equal(p.listeners(), before, "listeners of the frame are left on the document or window");

  el.removeAttribute("toolbar");
  await p.flush();
  assert.ok(tabs(el).includes("Home"));
  el.setAttribute("mode", "embedded");
  await setMode(el, "embedded"); // what element.js does on the change
  await p.flush();
  assert.equal(el._officeFrame, null);
  assert.ok(el.shadowRoot.children.some((n) => n.getAttribute("role") === "toolbar"), "the embedded toolbar is not in the element");
});

test("a read-only change swaps the ribbon in place", async () => {
  // Catches: an editor's ribbon over a read-only document (or a viewer's over an editable one), and one more set of listeners per switch.
  const el = await open({}, { readonly: true });
  assert.ok(!tabs(el).includes("Insert"));
  const switchTo = async (readonly) => {
    el._readonly = readonly;
    el.dispatchEvent(new CustomEvent("nitro-mode", { detail: { readonly } }));
    await p.flush();
  };
  await switchTo(false);
  assert.ok(tabs(el).includes("Insert"));
  const counts = () => [p.listeners(), el.listeners.length];
  const once = counts();
  for (const ro of [true, false, true, false]) await switchTo(ro);
  assert.deepEqual(counts(), once);
  assert.equal(el.shadowRoot.querySelectorAll(".nx-frame").length, 1);
});

test("keys and popups: the ribbon's are its own, the document's go where they went", async () => {
  // Catches: an arrow key in the Font box moving the cell selection (the frame's events pass el.shadowRoot), and a popup of the document drawn over the ribbon.
  const el = await open();
  const got = [];
  const onKey = (e) => got.push(e.key);
  el.shadowRoot.addEventListener("keydown", onKey);
  const font = frame(el).querySelector("[data-box=font]");
  assert.ok(font);
  p.key(font, "ArrowLeft");
  assert.deepEqual(got, []);
  p.key(el._v, "ArrowDown");
  assert.deepEqual(got, ["ArrowDown"]);
  el.shadowRoot.removeEventListener("keydown", onKey);
  p.key(el._v, "ArrowUp");
  assert.deepEqual(got, ["ArrowDown"]);

  const popup = p.doc.createElement("div");
  el.shadowRoot.appendChild(popup);
  assert.equal(popup.assignedSlot?.closest(".stage"), frame(el).querySelector(".stage"));
  const style = p.doc.createElement("style");
  el.shadowRoot.append(style);
  assert.equal(style.parentNode, el.shadowRoot);
});

test("a menu placed in viewport terms stays out of the frame", async () => {
  // Catches: right-click and AutoFilter menus opening away from the pointer, placed in the frame's box instead of the window.
  const el = await open();
  const menu = p.doc.createElement("div");
  menu.setAttribute("data-position", "fixed");
  el.shadowRoot.append(menu);
  assert.equal(menu.parentNode, el.shadowRoot);
  const pane = p.doc.createElement("div");
  el.shadowRoot.append(pane);
  assert.equal(pane.parentNode.className, "nx-frame");
});

test("two editors on a page do not hear each other", async () => {
  // Catches: Ctrl+Page Down in one workbook (or in the host's own page) turning the sheets of every editor on it.
  const [a, b] = [await open(), await open()];
  for (const el of [a, b]) {
    el._ch.innerHTML = '<div class="t"><button data-g="0" aria-current="true">One</button><button data-g="1">Two</button></div>';
    el.dispatchEvent(new CustomEvent("nx-chrome"));
  }
  await p.flush();
  const sheets = (el) => el.actions.filter(([op]) => op === "sheet").map(([, arg]) => arg);
  p.key(p.doc.body, "PageDown", { ctrlKey: true });
  p.key(a._v, "PageDown", { ctrlKey: true });
  await p.flush();
  assert.deepEqual([sheets(a), sheets(b)], [["1"], []]);
});

test("the host's own buttons are on the Home tab, and hidden commands are not", async () => {
  // Catches: `el.ribbon` and registered commands, drawn by the old toolbar of mode=full, gone with it.
  const el = await open();
  el._rbAdds = () => [{ id: "acme.review", label: "Send for review", group: "Review" }, { id: "acme.paste", label: "Paste <b>", group: "Clipboard" }];
  el._rbHide = () => new Set(["home.bold", "file.open"]);
  el._officeFrame.syncCommands();
  const root = frame(el);
  const review = root.querySelector('[data-hcmd="acme.review"]');
  assert.equal(review.closest(".rg").getAttribute("aria-label"), "Review");
  assert.equal(root.querySelector('[data-hcmd="acme.paste"]').closest(".rg").getAttribute("aria-label"), "Clipboard");
  review.click(1);
  await p.flush();
  assert.ok(el.actions.some(([op, id]) => op === "cmd" && id === "acme.review"));
  assert.equal(root.querySelector('[data-testid="ribbon-command-home.bold"]').hidden, true);
  assert.equal(root.querySelector('[data-testid="ribbon-command-home.italic"]').hidden, false);
  assert.equal(root.querySelector("[data-f=open]").hidden, true);
});

test("the title bar follows the document", async () => {
  // Catches: the frame of an open document reading as empty (no name, sheet tabs held back), and a `file-name` the host sets shown nowhere.
  const el = await open({}, { readonly: true });
  const root = frame(el);
  const title = () => root.querySelector("[data-doc]").textContent;
  assert.equal(root.hasAttribute("data-nofile"), true);
  el._d = { _name: "budget.xlsx" };
  el.dispatchEvent(new CustomEvent("nitro-ready"));
  await p.flush();
  assert.deepEqual([title(), root.querySelector("[data-state]").textContent, root.hasAttribute("data-nofile")], ["budget.xlsx", "Read-only", false]);
  el.setAttribute("file-name", "Q3 budget");
  await p.flush();
  assert.equal(title(), "Q3 budget");
  el.dispatchEvent(new CustomEvent("nitro-loadstart"));
  assert.equal(root.hasAttribute("data-nofile"), true, "the old document's tabs show while the next one opens");
});

test("File > New asks the host first", async () => {
  // Catches: New replacing the host's document although its `nitro-command` listener said no.
  const el = await open();
  let loads = 0;
  el.loadFile = async () => void loads++;
  const veto = (e) => e.detail.id === "file.new" && e.preventDefault();
  el.addEventListener("nitro-command", veto);
  frame(el).querySelector("[data-f=new]").click(1);
  await p.flush();
  assert.equal(loads, 0);
  el.removeEventListener("nitro-command", veto);
  frame(el).querySelector("[data-f=new]").click(1);
  await p.flush();
  assert.equal(loads, 1);
});

test("the frame wears the element's theme, and leaves the page's own alone", async () => {
  // Catches: a brand theme that stops at the document, page CSS tokens (`--nx-accent` on the element) overridden by a preset, and `<html data-theme>` changed by an editor on the page.
  const el = await open();
  assert.equal(frame(el).getAttribute("data-theme"), null);
  assert.equal(frame(el).style.getPropertyValue("--nx-accent"), "");
  applyTheme(el, { accent: "#0b6e4f" });
  await p.flush();
  assert.equal(frame(el).style.getPropertyValue("--nx-accent"), "#0b6e4f");
  assert.equal(p.doc.documentElement.hasAttribute("data-theme"), false);
});
