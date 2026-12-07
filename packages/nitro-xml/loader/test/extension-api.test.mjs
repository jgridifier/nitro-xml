// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { registerCommand, registerContextItem, configureCommands, executeCommand, ctxItems, state } from "../lazy/ext.js";

globalThis.requestAnimationFrame ??= (f) => setTimeout(f, 0);
const fakeEl = (localName = "nitro-docx") => {
  const errors = [];
  return { localName, _readonly: false, document: {}, errors, _emitError: (e) => errors.push(e), dispatchEvent: () => true, shellAction: async () => ({}) };
};
const code = (p) => p.then(() => "resolved", (e) => e.code);

describe("extension API registration", () => {
  it("rejects every invalid registration with a code and leaves the registry untouched", async () => {
    // Catches: a rejected registration that still half-registers (id taken, shortcut claimed) so the corrected retry fails as a duplicate
    const el = fakeEl();
    const ok = { id: "acme.one", label: "One", onClick() {}, shortcut: "Mod+Alt+K" };
    assert.equal(await code(registerCommand(el, { ...ok, id: "bold" })), "bad_extension");
    assert.equal(await code(registerCommand(el, { ...ok, id: "home.mine" })), "duplicate_id");
    assert.equal(await code(registerCommand(el, { ...ok, onClick: undefined })), "bad_extension");
    assert.equal(await code(registerCommand(el, { ...ok, shortcut: "Mod+B" })), "shortcut_conflict");
    assert.equal(await code(registerCommand(el, { ...ok, menu: [{ id: "a", label: "A", onClick() {} }] })), "bad_extension");
    assert.equal(state(el).cmds.size, 0);
    await registerCommand(el, ok);
    assert.equal(await code(registerCommand(el, { ...ok, id: "acme.two" })), "shortcut_conflict", "a claimed shortcut is refused");
    assert.equal(await code(registerContextItem(el, { id: "acme.one", label: "x", onClick() {} })), "duplicate_id", "ids are shared by commands and items");
  });

  it("disposing a registration frees its id and shortcut for reuse", async () => {
    // Catches: a disposed command whose shortcut stays claimed, so React re-registering on every render throws shortcut_conflict
    const el = fakeEl();
    const def = { id: "acme.one", label: "One", onClick() {}, shortcut: "Mod+Alt+K" };
    (await registerCommand(el, def)).dispose();
    await registerCommand(el, def);
    assert.equal(state(el).cmds.size, 1);
  });

  it("configureCommands is all-or-nothing and executeCommand honours it", async () => {
    // Catches: one unknown id in configureCommands leaving the earlier ids applied, or a disabled built-in still executing
    const el = fakeEl();
    await configureCommands(el, { disable: ["home.bold"] });
    assert.equal(await code(configureCommands(el, { hide: ["home.italic", "home.bolt"] })), "unknown_command");
    assert.deepEqual([...state(el).dis], ["home.bold"]);
    assert.equal(await code(executeCommand(el, "home.bold")), "disabled");
    assert.equal(await code(executeCommand(el, "home.italic", { x: 1 })), "bad_argument");
  });

  it("a throwing predicate hides its row and reports an error instead of breaking the menu", async () => {
    // Catches: one host `when` that throws taking the whole context menu (built-in rows included) down with it
    const el = fakeEl("nitro-xlsx");
    await registerContextItem(el, { id: "acme.bad", label: "Bad", when: () => { throw new Error("boom"); }, onClick() {} });
    await registerContextItem(el, { id: "acme.good", label: "Good", area: "cell", onClick() {} });
    const rows = ctxItems(el, "cell");
    assert.deepEqual(rows.map((r) => r.id), ["acme.good"]);
    assert.equal(el.errors[0].code, "extension_callback");
    assert.deepEqual(ctxItems(el, "row").map((r) => r.id), [], "area filter");
  });
});
