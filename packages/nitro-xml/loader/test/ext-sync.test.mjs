// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { createExtensionSync, syncExtension } from "../lazy/ext-sync.js";

const flush = () => new Promise((r) => setTimeout(r, 0));
function fakeEl() {
  const log = [];
  const regs = new Map();
  const el = {
    log,
    regs,
    configureCommands: async (c) => void log.push(["configure", c]),
    openPane: async (id) => void log.push(["open", id]),
    closePane: async () => void log.push(["close"]),
  };
  for (const m of ["registerCommand", "registerContextItem", "registerPane"]) {
    el[m] = async (d) => {
      if (regs.has(d.id)) throw new Error("duplicate " + d.id);
      regs.set(d.id, d);
      log.push([m, d.id]);
      return { id: d.id, dispose: () => (regs.delete(d.id), log.push(["dispose", d.id])) };
    };
  }
  return el;
}

describe("createExtensionSync", () => {
  it("a re-render that changes only a closure re-registers nothing and calls the newest closure", async () => {
    // Catches: a React/Vue re-render re-registering every command (ribbon flicker, shortcut_conflict against the previous copy) or calling a stale closure
    const el = fakeEl();
    const s = createExtensionSync(el, (e) => assert.fail(e));
    const calls = [];
    s.update({ commands: [{ id: "acme.a", label: "A", onClick: () => calls.push(1) }] });
    await flush();
    s.update({ commands: [{ id: "acme.a", label: "A", onClick: () => calls.push(2) }] });
    await flush();
    el.regs.get("acme.a").onClick();
    assert.deepEqual(calls, [2]);
    assert.equal(el.log.filter((l) => l[0] === "registerCommand").length, 1);
  });

  it("a changed definition disposes the old registration before registering the new one; removal disposes", async () => {
    // Catches: re-registering a command with a changed shortcut colliding with its own previous registration
    const el = fakeEl();
    const errors = [];
    const s = createExtensionSync(el, (e) => errors.push(e));
    s.update({ commands: [{ id: "acme.a", label: "A", shortcut: "Mod+Alt+K", onClick() {} }] });
    await flush();
    s.update({ commands: [{ id: "acme.a", label: "A", shortcut: "Mod+Alt+J", onClick() {} }] });
    await flush();
    assert.deepEqual(el.log.map((l) => l.join(":")), ["registerCommand:acme.a", "dispose:acme.a", "registerCommand:acme.a"]);
    s.update({ commands: [] });
    await flush();
    assert.equal(el.regs.size, 0);
    assert.deepEqual(errors, []);
  });

  it("registration errors reach onError and pane opens wait for the pane", async () => {
    // Catches: a wrapper swallowing an invalid registration, or opening a pane before it is registered
    const el = fakeEl();
    el.registerCommand = async () => Promise.reject(new Error("bad"));
    const errors = [];
    const s = createExtensionSync(el, (e) => errors.push(e.message));
    s.update({ commands: [{ id: "acme.a", label: "A", onClick() {} }], panes: [{ id: "acme.p", title: "P", render() {} }], openPane: "acme.p" });
    await flush();
    assert.deepEqual(errors, ["bad"]);
    assert.ok(el.log.findIndex((l) => l[0] === "registerPane") < el.log.findIndex((l) => l[0] === "open"));
  });
});

describe("syncExtension", () => {
  it("keeps one sync per element across calls", async () => {
    // Catches: the Vue wrapper's per-call helper creating a fresh sync each time (every prop change re-registering, duplicate_id)
    const el = fakeEl();
    const spec = { commands: [{ id: "acme.a", label: "A", onClick() {} }] };
    syncExtension(el, spec, (e) => assert.fail(e));
    await flush();
    syncExtension(el, { ...spec }, (e) => assert.fail(e));
    await flush();
    assert.equal(el.log.filter((l) => l[0] === "registerCommand").length, 1);
  });
});
