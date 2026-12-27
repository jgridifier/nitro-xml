// SPDX-License-Identifier: MIT
import { it } from "node:test";
import assert from "node:assert/strict";
import { shiftOf } from "../lazy/spell.js";

const at = (was, now, word) => {
  const s = was.indexOf(word);
  return shiftOf(was, now, s, s + word.length);
};

it("an underline follows its word through an edit elsewhere in the paragraph", () => {
  // Catches: the red underline staying where the word was while the typing pushes the word along.
  assert.equal(at("a reprot b", "a reprot b", "reprot"), 0);
  assert.equal(at("a reprot b", "a new reprot b", "reprot"), 4);
  assert.equal(at("a new reprot b", "a reprot b", "reprot"), -4);
  assert.equal(at("a reprot b", "a reprot bcd", "reprot"), 0);
  assert.equal(at("a reprot", "a reprot\n", "reprot"), 0);
  assert.equal(at("a reprot", "a reprot ", "reprot"), 0);
});

it("a word that was edited loses its underline until it is checked again", () => {
  // Catches: a corrected word still underlined, or the underline of a longer word covering only its old letters.
  assert.equal(at("a reprot b", "a report b", "reprot"), null);
  assert.equal(at("a reprot b", "a reprots b", "reprot"), null);
  assert.equal(at("a reprot b", "a xreprot b", "reprot"), null);
  assert.equal(at("a reprot b", "a b", "reprot"), null);
});
