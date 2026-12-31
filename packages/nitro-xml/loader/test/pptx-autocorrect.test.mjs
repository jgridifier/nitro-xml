// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { applyAutocorrect, engineOptions, OPTIONS, saved } from "../lazy/pptx-autocorrect.js";
import { tabsFor } from "../lazy/ribbon/commands.js";

const store = (text) => ({ getItem: () => text });
const element = (attrs = {}, lang) => ({ getAttribute: (n) => attrs[n] ?? null, closest: () => (lang ? { getAttribute: () => lang } : null) });

describe("PowerPoint AutoCorrect options", () => {
  it("has everything on until the user turns something off, whatever the storage holds", () => {
    // Catches: AutoCorrect off for everyone who never opened the dialog, or a damaged saved value breaking the editor.
    for (const text of [null, "not json", "[]", "{}"]) assert.ok(Object.values(saved(store(text))).every(Boolean), String(text));
    assert.ok(Object.values(saved({ getItem: () => { throw new Error("denied"); } })).every(Boolean), "no storage");
    const some = saved(store('{"quotes":false,"other":false}'));
    assert.equal(some.quotes, false);
    assert.equal(some.sentences, true);
    assert.deepEqual(Object.keys(some), OPTIONS.map(([k]) => k));
  });

  it("tells the engine the options and the language, or nothing when the element turns it off", async () => {
    // Catches: autocorrect="off" ignored, English word fixes made in a German page, or the options sent to another op.
    const all = saved(store(null));
    assert.equal(engineOptions(element({ autocorrect: "off" }), all), "");
    assert.equal(JSON.parse(engineOptions(element({}, "de-DE"), all)).english, false);
    assert.equal(JSON.parse(engineOptions(element({}, "en-GB"), all)).english, true);
    const sent = [];
    await applyAutocorrect(element({ autocorrect: "OFF" }), async (...a) => sent.push(a));
    assert.deepEqual(sent, [["pptx-autocorrect", ""]]);
  });

  it("opens from Review while editing PowerPoint", () => {
    // Catches: the options unreachable from the ribbon, or offered to a reader.
    const has = (edit) => (tabsFor("pptx", "Slide", edit).Review || []).some((g) => g.big.some((b) => b.dlg === "autocorrect"));
    assert.equal(has(true), true);
    assert.equal(has(false), false);
  });
});
