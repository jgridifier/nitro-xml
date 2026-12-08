// SPDX-License-Identifier: MIT
// Declarative front for the extension API, shared by the React, Vue, Svelte and Angular wrappers (lazy chunk).
// A wrapper hands over the current lists on every change; this registers new or changed entries, disposes removed
// ones, and keeps handlers fresh without re-registering: functions are called through the latest list, so a
// re-render that only changes a closure does not flicker the ribbon or re-run a pane's render.
// A failed registration or dispose goes to `onError` (the wrapper's `onError` prop) and to the element as `nitro-error`
// with `{code, message, extensionId, kind}`, once; the chain continues for later updates. Nothing is swallowed.

const KINDS = [
  ["commands", "registerCommand", "command"],
  ["contextItems", "registerContextItem", "contextItem"],
  ["panes", "registerPane", "pane"],
];

/** JSON of the data fields: functions count as present, nothing else about them matters. */
const sig = (d) => JSON.stringify(d, (_k, v) => (typeof v === "function" ? 1 : v));

/**
 * @param {HTMLElement & Record<string, any>} el a `<nitro-xlsx|docx|pptx>` element
 * @param {(e: Error) => void} onError
 */
export function createExtensionSync(el, onError) {
  const live = new Map(); // "commands:acme.x" -> { sig, reg: Promise<handle> }
  let latest = { commands: [], contextItems: [], panes: [] };
  let config = JSON.stringify({ hide: [], disable: [] });
  let open;
  let alive = true;
  /** Report once to `onError` and as `nitro-error`; `what` is "register" | "dispose" | "configure" | "pane". */
  const fail = (e, what, kind, id) => {
    if (!alive && what !== "dispose") return; // tearing down still reports a dispose that failed
    const base = e instanceof Error ? e : new Error(String(e));
    const code = (e && e.code) || `extension_${what}_failed`;
    const err = Object.assign(new Error(base.message, { cause: base }), { code, extensionId: id, kind });
    onError(err);
    el.dispatchEvent?.(new CustomEvent("nitro-error", { detail: { code, message: err.message, extensionId: id, kind }, bubbles: true, composed: true }));
  };

  const find = (kind, id) => latest[kind].find((d) => d.id === id);
  /** The def with every function replaced by a call into the latest list. */
  const proxy = (kind, d) => {
    const out = { ...d };
    for (const k of Object.keys(d)) if (typeof d[k] === "function") out[k] = (...a) => find(kind, d.id)?.[k]?.(...a);
    if (Array.isArray(d.menu)) {
      out.menu = d.menu.map((m) => {
        const o = { ...m };
        for (const k of Object.keys(m)) if (typeof m[k] === "function") o[k] = (...a) => find(kind, d.id)?.menu?.find((x) => x.id === m.id)?.[k]?.(...a);
        return o;
      });
    }
    return out;
  };
  const drop = (key) => {
    const old = live.get(key);
    live.delete(key);
    // `reg` resolves null for a registration that failed (reported when it did), so there is nothing to dispose then.
    old && old.reg.then((r) => r && r.dispose()).catch((e) => fail(e, "dispose", old.kind, old.id));
  };

  function update(next) {
    if (!alive) return;
    latest = { commands: next.commands || [], contextItems: next.contextItems || [], panes: next.panes || [] };
    for (const [kind, method, one] of KINDS) {
      const want = new Set();
      for (const d of latest[kind]) {
        const key = kind + ":" + d.id;
        want.add(key);
        const s = sig(d);
        const have = live.get(key);
        if (have && have.sig === s) continue;
        if (have) drop(key);
        // Registered after the previous one is gone, so a changed shortcut or id never collides with its own old self.
        const reg = (have ? have.reg : Promise.resolve())
          .then(() => (alive ? el[method](proxy(kind, d)) : null))
          .catch((e) => (fail(e, "register", one, d.id), null));
        live.set(key, { sig: s, reg, kind: one, id: d.id });
      }
      for (const key of [...live.keys()]) if (key.startsWith(kind + ":") && !want.has(key)) drop(key);
    }
    const c = sig({ hide: next.hide || [], disable: next.disable || [] });
    if (c !== config) {
      config = c;
      el.configureCommands({ hide: next.hide || [], disable: next.disable || [] }).catch((e) => fail(e, "configure", "commands"));
    }
    if (next.openPane !== open) {
      const id = next.openPane;
      open = id;
      const pane = id ? live.get("panes:" + id) : null;
      // A pane that is not registered yet opens as soon as it is; one that never is rejects through `onError`.
      // A pane whose registration failed was reported then; opening it would only report the same failure again.
      if (id) (pane ? pane.reg : Promise.resolve(true)).then((r) => r && alive && el.openPane(id)).catch((e) => fail(e, "pane", "pane", id));
      else if (id === null) el.closePane().catch((e) => fail(e, "pane", "pane", undefined));
    }
  }

  return {
    update,
    dispose() {
      alive = false;
      for (const key of [...live.keys()]) drop(key);
    },
  };
}

const bound = new WeakMap();
/** One-call form for thin wrappers: the first call for an element creates its sync, every call updates it. The element going away releases it. */
export function syncExtension(el, spec, onError) {
  let s = bound.get(el);
  if (!s) bound.set(el, (s = createExtensionSync(el, onError)));
  s.update(spec);
}
