// SPDX-License-Identifier: MIT
// Catches: an engine refusal of `shellAction("cmd", ...)` from a shell click, the find box, a chrome hotkey, the Help
// shortcut or `execCommand` rejecting with nobody listening, so no `nitro-error` reaches the host and the user is told
// nothing (#1278).
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { bindShell } from "../lazy/shell-bind.js";
import { attachRibbon } from "../lazy/host-ribbon.js";

const refusal = () => Object.assign(new Error("cells.insert on a cell range needs a shift direction"), { code: "refused" });
const settle = () => new Promise((r) => setImmediate(r));
const quiet = { classList: { contains: () => false } };

/** A shell whose engine refuses every action; `errors` is what the host hears (`_emitError` raises `nitro-error`). */
const refusingShell = (extra = {}) => {
  const errors = [];
  const calls = [];
  const ch = { querySelector: () => ({ dataset: { hk: "ArrowDown:nav-next" } }) };
  const host = {
    _readonly: true,
    _ch: ch,
    _d: { editorKey: async () => ({ handled: false }), matchShortcut: async () => ({ action: "help" }) },
    shellAction: async (op, arg) => {
      calls.push([op, arg]);
      throw refusal();
    },
    _emitError: (e) => errors.push(e),
    ...extra,
  };
  bindShell.call(host);
  return { host, ch, errors, calls };
};

describe("a refused command reaches nitro-error (#1278)", () => {
  it("from a click on a chrome button", async () => {
    const { ch, errors, calls } = refusingShell();
    ch.onclick({ target: { closest: () => ({ dataset: { a: "cmd", g: "cells.insert" } }) } });
    await settle();
    assert.deepEqual(calls, [["cmd", "cells.insert"]]);
    assert.equal(errors.length, 1);
    assert.equal(errors[0].code, "refused");
  });

  it("from the repair notice's dismiss button, without handing focus back", async () => {
    let focused = 0;
    const { ch, errors } = refusingShell({ _v: { focus: () => focused++ } });
    ch.onclick({ target: { closest: () => ({ dataset: { a: "repair-dismiss", g: "" } }) } });
    await settle();
    assert.equal(errors.length, 1);
    assert.equal(focused, 0);
  });

  it("from typing in the find box", async () => {
    const { ch, errors, calls } = refusingShell();
    ch.oninput({ target: { classList: { contains: (c) => c === "q" }, value: "revenue" } });
    await settle();
    assert.deepEqual(calls, [["find-query", "revenue"]]);
    assert.equal(errors.length, 1);
  });

  it("from a chrome hotkey", async () => {
    const { host, errors, calls } = refusingShell();
    host.onkeydown({ key: "ArrowDown", target: quiet, preventDefault() {} });
    await settle();
    assert.deepEqual(calls, [["nav-next", ""]]);
    assert.equal(errors.length, 1);
  });

  it("from the Help shortcut", async () => {
    const { host, errors, calls } = refusingShell({ _readonly: false });
    host.onkeydown({ key: "F1", ctrlKey: true, target: quiet, preventDefault() {} });
    await settle();
    assert.deepEqual(calls, [["diagnostics-toggle", ""]]);
    assert.equal(errors.length, 1);
  });

  it("from el.execCommand, which returns at once", async () => {
    const errors = [];
    const el = {
      localName: "nitro-xlsx",
      _readonly: false,
      _ch: null,
      shellAction: async () => {
        throw refusal();
      },
      dispatchEvent: () => true,
      _emitError: (e) => errors.push(e),
    };
    attachRibbon(el);
    assert.equal(el.execCommand("format.cells"), true);
    await settle();
    assert.equal(errors.length, 1);
    assert.equal(errors[0].code, "refused");
  });
});
