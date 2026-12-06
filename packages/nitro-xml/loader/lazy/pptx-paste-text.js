// SPDX-License-Identifier: MIT
// PowerPoint paste of plain text that did not come from an in-deck shape copy, with the slide (not a
// text caret) focused: a new text box centred on the slide, carrying the text (one paragraph per line),
// selected, placed by one undoable `insert.text-box` edit.
import { applyChromePatch } from "./chrome-patch.js";

const WIDTH = 360;
const LINE = 29; // px per 18pt line, with the box's insets added once

/** @param {HTMLElement} el the nitro-pptx element @param {string} text non-blank clipboard text */
export async function pasteTextBox(el, text) {
  const stage = el.shadowRoot && el.shadowRoot.querySelector("[aria-roledescription=slide]");
  if (!stage) throw Object.assign(new Error("no slide to paste text onto"), { name: "NitroError", code: "no_slide" });
  const body = text.replace(/\r\n?/g, "\n").replace(/\n+$/, "");
  const lines = body.split("\n").length;
  const w = stage.offsetWidth;
  const h = stage.offsetHeight;
  const width = Math.min(WIDTH, w);
  const height = Math.min(h, LINE * lines + 14);
  const spec = { command: "insert.text-box", x: (w - width) / 2, y: (h - height) / 2, width, height, text: body };
  el._d && el._d._events && el._d._events.flushNow && el._d._events.flushNow();
  const patch = await el._d.applyEdit(JSON.stringify(spec));
  patch && el._ch && applyChromePatch(el._ch, JSON.parse(patch));
  el._tick();
}
