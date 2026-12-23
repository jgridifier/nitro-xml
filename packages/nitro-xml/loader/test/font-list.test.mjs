// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { OFFICE_FONTS, completeFace, fontSections, isCurrentEntry } from "../lazy/ribbon/font-list.js";

describe("Font list sections (#1214)", () => {
  const read = { major: "Calibri Light", minor: "Calibri", used: ["Zapfino", "verdana"] };

  it("names the theme faces, and lists each face once with the deck's own spelling, sorted", () => {
    // Catches: theme entries missing their (Headings) / (Body) labels, a face listed twice because the deck spells it
    // "verdana" and the curated list "Verdana", and an unsorted All Fonts list.
    const s = fontSections(read, []);
    assert.deepEqual(
      s.theme.map((t) => t.label),
      ["Calibri Light (Headings)", "Calibri (Body)"],
    );
    assert.equal(s.all.filter((f) => f.toLowerCase() === "verdana").length, 1);
    assert.ok(s.all.includes("verdana") && !s.all.includes("Verdana"));
    assert.ok(s.all.includes("Zapfino") && OFFICE_FONTS.every((f) => s.all.some((x) => x.toLowerCase() === f.toLowerCase())));
    const sorted = [...s.all].sort((a, b) => a.localeCompare(b, "en", { sensitivity: "base" }));
    assert.deepEqual(s.all, sorted);
  });

  it("filters every section and completes the first face that starts with the typed text", () => {
    // Catches: the filter leaving recent or theme entries that do not match, and completion offering a face that only
    // contains the text (not starts with it).
    const s = fontSections(read, ["Georgia", "Impact"], "ge");
    assert.deepEqual(s.recent, ["Georgia"]);
    assert.equal(s.theme.length, 0);
    assert.ok(s.all.every((f) => f.toLowerCase().includes("ge")));
    const all = fontSections(read, ["Impact"]);
    assert.equal(completeFace(all, "calibri l"), "Calibri Light");
    assert.equal(completeFace(all, "light"), null);
    assert.equal(completeFace(all, ""), null);
  });

  it("leaves a theme entry out when the theme names no face", () => {
    // Catches: a "null (Headings)" entry when the theme has no major font.
    const s = fontSections({ major: null, minor: "Aptos", used: [] }, []);
    assert.deepEqual(
      s.theme.map((t) => t.label),
      ["Aptos (Body)"],
    );
  });

  it("gives each theme entry its reference and marks the entry for the reference the runs store (#1245)", () => {
    // Catches: a Theme Fonts pick storing the face name instead of +mj-lt / +mn-lt, a run that stores +mj-lt marking
    // no entry (or the Body one, or the same face under All Fonts), and a run that names the theme's face marking the
    // Theme Fonts entry as if it stored the reference.
    const s = fontSections(read, []);
    assert.deepEqual(
      s.theme.map((t) => t.ref),
      ["+mj-lt", "+mn-lt"],
    );
    const headings = { face: "Calibri Light", group: "theme", ref: "+mj-lt" };
    const body = { face: "Calibri", group: "theme", ref: "+mn-lt" };
    const lightInAll = { face: "Calibri Light", group: "all" };
    const usesMajor = { face: "Calibri Light", ref: "+mj-lt" };
    assert.equal(isCurrentEntry(headings, usesMajor), true);
    assert.equal(isCurrentEntry(body, usesMajor), false);
    assert.equal(isCurrentEntry(lightInAll, usesMajor), false);
    // An East Asian reference to the Headings face still marks Headings.
    assert.equal(isCurrentEntry(headings, { face: "Calibri Light", ref: "+MJ-EA" }), true);
    // Negative control: the face named outright marks its All Fonts entry, not the theme's.
    const namesFace = { face: "calibri light", ref: "" };
    assert.equal(isCurrentEntry(lightInAll, namesFace), true);
    assert.equal(isCurrentEntry(headings, namesFace), false);
    assert.equal(isCurrentEntry(lightInAll, { face: "", ref: "" }), false);
  });
});
