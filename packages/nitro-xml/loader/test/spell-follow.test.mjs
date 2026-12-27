// SPDX-License-Identifier: MIT
import { it } from "node:test";
import assert from "node:assert/strict";
import { placeOf } from "../lazy/spell.js";

const at = (was, now, word = "reprot") => {
  const s = was.indexOf(word);
  return placeOf(was, now, s, s + word.length);
};

it("an underline follows its word through an edit elsewhere in the paragraph", () => {
  // Catches: the red underline staying where the word was while the typing pushes the word along.
  assert.equal(at("a reprot b", "a reprot b"), 2);
  assert.equal(at("a reprot b", "a new reprot b"), 6);
  assert.equal(at("a new reprot b", "a reprot b"), 2);
  assert.equal(at("a reprot b", "a reprot bcd"), 2);
  assert.equal(at("a reprot", "a reprot\n"), 2);
  assert.equal(at("reprot b", " reprot b"), 1);
});

it("an underline survives a line break that the edit moved", () => {
  // Catches: every underline between the caret and the next line break vanishing until the typing pauses.
  assert.equal(at("one reprot two\nthree", "one w reprot\ntwo three"), 6);
  assert.equal(at("one reprot two\nthree", "one wwwww\nreprot two three"), 10);
});

it("a word that was edited loses its underline until it is checked again", () => {
  // Catches: a corrected word still underlined, or the underline of a longer word covering only its old letters.
  for (const now of ["a report b", "a reprots b", "a xreprot b", "a rep rot b", "a b", ""]) assert.equal(at("a reprot b", now), null, now);
});
