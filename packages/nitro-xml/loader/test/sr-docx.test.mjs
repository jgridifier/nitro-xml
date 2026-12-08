// SPDX-License-Identifier: MIT
import test from "node:test";
import assert from "node:assert/strict";
import { caretSpeech } from "../lazy/sr-docx.js";

const at = (line, offset) => ({ line, offset });

test("Ctrl+Arrow speaks the word that starts at the caret, not one character or the whole line", () => {
  // Catches: word jumps reading a single letter (or the whole line) instead of the word, as Word with NVDA does.
  const move = { key: "ArrowRight", ctrl: true, alt: false };
  assert.equal(caretSpeech(move, at("one two three", 4), ""), "two");
  assert.equal(caretSpeech(move, at("one two", 7), ""), "blank");
});

test("a caret past an astral character still reads the right character", () => {
  // Catches: UTF-16 offsets slicing a surrogate pair, so Left/Right read half an emoji.
  const move = { key: "ArrowLeft", ctrl: false, alt: false };
  assert.equal(caretSpeech(move, at("a😀b", 1), ""), "😀");
  assert.equal(caretSpeech(move, at("a b", 1), ""), "space");
});

test("a long selection is cut so Select All does not read the document aloud", () => {
  // Catches: Ctrl+A announcing every character of the selection.
  const said = caretSpeech({ key: "ArrowRight", ctrl: false, alt: false }, at("x", 0), "y".repeat(5000));
  assert.ok(said.length < 260 && said.endsWith("… selected"), said.length);
});
