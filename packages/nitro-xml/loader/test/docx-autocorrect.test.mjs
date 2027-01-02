// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { applyAutocorrect } from "../lazy/pptx-autocorrect.js";
import { tabsFor } from "../lazy/ribbon/commands.js";

describe("Word AutoCorrect options", () => {
  it("sends Word its own op and opens from Review while editing", async () => {
    // Catches: a Word document left without AutoCorrect because the options went to PowerPoint's op, or no way to turn it off.
    const sent = [];
    const el = { localName: "nitro-docx", getAttribute: () => null, closest: () => null };
    await applyAutocorrect(el, async (...a) => sent.push(a));
    assert.equal(sent[0][0], "docx-autocorrect");
    const { quotes, links, borders } = JSON.parse(sent[0][1]);
    assert.deepEqual([quotes, links, borders], [true, true, true]);
    const has = (edit) => (tabsFor("docx", "Page", edit).Review || []).some((g) => g.big?.some((b) => b.dlg === "autocorrect"));
    assert.deepEqual([has(true), has(false)], [true, false]);
  });
});
