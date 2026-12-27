// SPDX-License-Identifier: MIT
// Excel data validation UI (#777), lazy: off the eager budget. The engine owns every rule decision
// (which rule covers a cell, list items, whether a value passes); this file only draws the pieces:
// the ▾ button on the active cell, its list, the input-message tip and the error alert, and relays
// the user's answer to the engine. Rules are read through `validation-*` shell ops on the
// `cell-text` worker channel (read-only: they neither mark the document dirty nor force a repaint).
import { applyChromePatch } from "./chrome-patch.js";
import { announcePrompt } from "./sr-xlsx.js";

const STYLE = `
.nx-dv-btn{position:absolute;z-index:7;box-sizing:border-box;margin:0;padding:0;display:none;align-items:center;justify-content:center;border:1px solid var(--xve-selection-border,#217346);background:var(--xve-ribbon-bg,#f3f3f3);color:#444;font:11px/1 system-ui,sans-serif;cursor:default}
.nx-dv-btn:hover{background:#e1e1e1}
.nx-dv-list{position:absolute;z-index:9;box-sizing:border-box;display:none;overflow-y:auto;max-height:170px;margin:0;padding:0;background:#fff;color:#222;border:1px solid #8a8a8a;box-shadow:0 3px 8px rgba(0,0,0,.25);font:13px/1.35 system-ui,sans-serif;outline:0}
.nx-dv-list [role=option]{padding:2px 8px;white-space:nowrap;cursor:default}
.nx-dv-list [role=option][aria-selected=true]{background:#cde6d7}
.nx-dv-list [role=option]:hover{background:#e4f1ea}
.nx-dv-tip{position:absolute;z-index:8;display:none;max-width:240px;box-sizing:border-box;padding:5px 8px;background:var(--nx-tip-bg,#ffffe1);color:var(--nx-tip-ink,#222);border:1px solid var(--nx-border-strong,var(--nx-border,#767676));border-radius:var(--nx-radius,2px);box-shadow:var(--nx-elev-2,0 2px 6px rgba(0,0,0,.2));font:var(--nx-text-sm,12px)/1.35 var(--nx-font-sans,system-ui,sans-serif);pointer-events:none;white-space:pre-wrap}
.nx-dv-tip b{display:block}
.nx-dv-trap{position:absolute;inset:0;z-index:50;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,.25)}
.nx-dv-dlg{box-sizing:border-box;min-width:280px;max-width:min(420px,92%);background:#fff;color:#222;border:1px solid #8a8a8a;box-shadow:0 6px 20px rgba(0,0,0,.35);font:13px/1.4 system-ui,sans-serif}
.nx-dv-dlg h2{margin:0;padding:6px 10px;font:600 13px/1.4 system-ui,sans-serif;background:#f0f0f0;border-bottom:1px solid #d0d0d0}
.nx-dv-body{display:flex;gap:10px;padding:14px 12px;align-items:flex-start}
.nx-dv-ico{font-size:22px;line-height:1}
.nx-dv-msg{white-space:pre-wrap;overflow-wrap:anywhere}
.nx-dv-foot{display:flex;justify-content:flex-end;gap:8px;padding:8px 12px 10px}
.nx-dv-foot button{min-width:72px;padding:3px 10px;font:13px system-ui,sans-serif}
`;

const ALERT = {
  stop: { icon: "✖", buttons: [["Retry", "retry"], ["Cancel", "cancel"]] },
  warning: { icon: "⚠", buttons: [["Yes", "allow"], ["No", "retry"], ["Cancel", "cancel"]], ask: "Do you want to continue?" },
  information: { icon: "ℹ", buttons: [["OK", "allow"], ["Cancel", "cancel"]] },
};

export function attach(el) {
  if (el._nxVal) {
    el._nxValDoc();
    return;
  }
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v) return;
  el._nxVal = 1;
  const ac = new AbortController();
  const listen = (t, type, fn, opts) => t.addEventListener(type, fn, { ...(opts || {}), signal: ac.signal });

  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "nx-dv-btn";
  btn.dataset.nxUi = "";
  btn.tabIndex = -1;
  btn.textContent = "▾";
  btn.setAttribute("aria-label", "Show list");
  btn.setAttribute("aria-haspopup", "listbox");
  btn.setAttribute("aria-expanded", "false");
  const list = document.createElement("div");
  list.className = "nx-dv-list";
  list.dataset.nxUi = "";
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", "Validation list");
  list.tabIndex = -1;
  const tip = document.createElement("div");
  tip.className = "nx-dv-tip";
  tip.setAttribute("role", "tooltip");
  tip.id = "nx-dv-tip";
  v.append(btn, list, tip);

  const editable = () => el.readonly === false && !!el._d;
  const fail = (code, e) =>
    el.dispatchEvent(new CustomEvent("nitro-error", { detail: { code, message: String((e && e.message) || e) }, bubbles: true, composed: true }));

  /** A read-only `validation-*` shell op, answered on the cell-text channel; resolves to its `v`. */
  const ask = async (op, arg = "") => {
    const d = el._d;
    let raw;
    if (d.handle) raw = d.handle.shellAction(op, arg);
    else raw = (await d._request("cell-text", () => d._worker.postMessage({ type: "cell-text", va: op, arg }))).result;
    return JSON.parse(raw).v;
  };

  const a1 = (row, col) => {
    let s = "";
    for (let n = col + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
    return s + (row + 1);
  };
  const editing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  const rectOf = (n) => {
    const r = n.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? r : null;
  };
  /** Client rect of the active cell: the live overlay when it is up, else the engine's own. */
  const activeBox = () => {
    for (const s of [".nx-sel-active", ".xg-active", ".xg-outline:not([hidden])"]) {
      const n = sr.querySelector(s);
      const r = n && rectOf(n);
      if (r) return r;
    }
    return null;
  };

  let cell = null; // { sheet, row, col, info } of the active cell, null while unknown
  let spokenPrompt = ""; // cell whose input message was last announced
  let seq = 0;
  let sig = "";
  let open = false;
  let hi = 0;

  // The input message is the active cell's description for assistive tech, whether or not it is on screen.
  const describe = (on) => {
    const t = el._nxpTa;
    if (!t) return;
    if (on) t.setAttribute("aria-describedby", tip.id);
    else if (t.getAttribute("aria-describedby") === tip.id) t.removeAttribute("aria-describedby");
  };
  const hideAll = () => {
    btn.style.display = "none";
    tip.style.display = "none";
    describe(false);
  };
  const closeList = (refocus) => {
    if (!open) return;
    open = false;
    list.style.display = "none";
    btn.setAttribute("aria-expanded", "false");
    if (refocus && el._nxpTa) el._nxpTa.focus({ preventScroll: true });
  };

  const place = () => {
    const box = activeBox();
    if (!box || !cell || !cell.info || editing()) {
      hideAll();
      if (open) closeList(false);
      return;
    }
    const vr = v.getBoundingClientRect();
    const left = box.left - vr.left;
    const top = box.top - vr.top;
    if (cell.info.arrow) {
      const s = Math.max(14, Math.min(20, Math.round(box.height - 2)));
      btn.style.cssText = `display:flex;width:${s}px;height:${s}px;left:${Math.round(left + box.width - s - 1)}px;top:${Math.round(top + (box.height - s) / 2)}px`;
    } else btn.style.display = "none";
    if (cell.info.prompt) {
      tip.innerHTML = "";
      if (cell.info.promptTitle) {
        const b = document.createElement("b");
        b.textContent = cell.info.promptTitle;
        tip.appendChild(b);
      }
      tip.appendChild(document.createTextNode(cell.info.prompt));
      tip.style.cssText = `display:block;left:${Math.round(left + 4)}px;top:${Math.round(top + box.height + 4)}px`;
      describe(true);
      // The tooltip is visual only: say the input message once when the cell is entered.
      const at = `${cell.sheet}:${cell.row}:${cell.col}`;
      if (spokenPrompt !== at) {
        spokenPrompt = at;
        announcePrompt(el, cell.info.promptTitle, cell.info.prompt);
      }
    } else {
      tip.style.display = "none";
      describe(false);
    }
    if (open) {
      list.style.left = Math.round(left) + "px";
      list.style.top = Math.round(top + box.height) + "px";
    }
  };

  let inflight = Promise.resolve();
  const refresh = () => (inflight = refreshNow());
  const refreshNow = async () => {
    if (!editable()) return hideAll();
    const box = activeBox();
    if (!box) return hideAll();
    if (editing()) return place();
    const d = el._d;
    const next = [Math.round(box.left), Math.round(box.top), Math.round(box.width), Math.round(box.height), d._position && d._position.sheet, d._nxMutGen | 0].join();
    if (next === sig && cell) return place();
    sig = next;
    const mine = ++seq;
    let r;
    try {
      r = await ask("validation-rule");
    } catch (e) {
      fail("validation_rule", e);
      return;
    }
    if (mine !== seq) return;
    // A late answer for the cell whose list is open must not pull the list away: Enter would then
    // fall on the grid. Only a different cell closes it.
    const same = cell && r && cell.sheet === r.sheet && cell.row === r.row && cell.col === r.col;
    if (open && same) return place();
    cell = r;
    if (open) closeList(false);
    place();
  };
  let raf = 0;
  const schedule = () => {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      void refresh();
    });
  };

  // ---- list ----
  const activeText = (box) => {
    const hit = sr
      .elementsFromPoint(box.left + box.width / 2, box.top + box.height / 2)
      .find((n) => n.classList && (n.classList.contains("xg-c") || n.classList.contains("xg-tx")));
    return hit ? hit.textContent : "";
  };
  const mark = (i) => {
    const opts = list.children;
    if (!opts.length) return;
    hi = Math.max(0, Math.min(opts.length - 1, i));
    [...opts].forEach((o, k) => o.setAttribute("aria-selected", k === hi ? "true" : "false"));
    opts[hi].scrollIntoView({ block: "nearest" });
    list.setAttribute("aria-activedescendant", opts[hi].id);
  };
  const openList = () => {
    if (!cell || !cell.info || !cell.info.arrow || open) return;
    const box = activeBox();
    if (!box) return;
    list.textContent = "";
    cell.info.items.forEach((text, i) => {
      const o = document.createElement("div");
      o.setAttribute("role", "option");
      o.id = "nx-dv-o" + i;
      o.textContent = text;
      list.appendChild(o);
    });
    if (!list.children.length) return;
    list.style.minWidth = Math.round(box.width) + "px";
    open = true;
    list.style.display = "block";
    btn.setAttribute("aria-expanded", "true");
    place();
    mark(Math.max(0, cell.info.items.indexOf(activeText(box))));
    list.focus({ preventScroll: true });
  };
  const pick = async (i) => {
    const text = cell && cell.info && cell.info.items[i];
    if (text == null) return;
    const { sheet, row, col } = cell;
    closeList(true);
    try {
      const res = await el._d.applyEdit(JSON.stringify({ command: "setCellInput", sheet, row, col, text }));
      let patch = null;
      try {
        patch = res && JSON.parse(res);
      } catch {
        /* the chrome payload is optional */
      }
      if (patch && el._ch) applyChromePatch(el._ch, patch);
      el._tick();
    } catch (e) {
      fail((e && e.code) || "validation_pick", e);
    }
  };

  listen(btn, "pointerdown", (e) => {
    e.preventDefault(); // keep focus on the grid
    e.stopPropagation();
  });
  listen(btn, "click", (e) => {
    e.stopPropagation();
    if (open) closeList(true);
    else openList();
  });
  listen(list, "pointerdown", (e) => {
    e.preventDefault();
    e.stopPropagation();
  });
  listen(list, "click", (e) => {
    const i = [...list.children].indexOf(e.target.closest("[role=option]"));
    if (i >= 0) void pick(i);
  });
  listen(list, "keydown", (e) => {
    const k = e.key;
    if (k === "ArrowDown" && !e.altKey) mark(hi + 1);
    else if (k === "ArrowUp" && !e.altKey) mark(hi - 1);
    else if (k === "Home") mark(0);
    else if (k === "End") mark(list.children.length - 1);
    else if (k === "Enter") void pick(hi);
    else if (k === "Escape" || k === "Tab" || (e.altKey && (k === "ArrowUp" || k === "ArrowDown"))) closeList(true);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  listen(list, "focusout", () => setTimeout(() => open && sr.activeElement !== list && closeList(false), 0));
  // Alt+Down opens the list of the active validated cell (Excel); the grid never sees the chord.
  listen(
    sr,
    "keydown",
    (e) => {
      if (e.key !== "ArrowDown" || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || open || !editable() || editing()) return;
      if (!cell || !cell.info || !cell.info.arrow) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      // Settle any in-flight rule query first so the list is built for the cell now active.
      void inflight.then(openList);
    },
    { capture: true },
  );

  // ---- alert ----
  const fire = (action, p) =>
    el.dispatchEvent(new CustomEvent("nitro-validation", { detail: { cell: p.cell, value: p.text, rule: p.rule, action }, bubbles: true, composed: true }));
  let showing = false;
  /** Modal Excel-style alert for a refused commit; resolves to retry | cancel | allow. */
  const alertDialog = (p) =>
    new Promise((resolve) => {
      const kind = ALERT[p.style] || ALERT.stop;
      const trap = document.createElement("div");
      trap.className = "nx-dv-trap";
      trap.setAttribute("role", "presentation");
      const dlg = document.createElement("div");
      dlg.className = "nx-dv-dlg";
      dlg.setAttribute("role", "alertdialog");
      dlg.setAttribute("aria-modal", "true");
      dlg.setAttribute("aria-labelledby", "nx-dv-t");
      dlg.setAttribute("aria-describedby", "nx-dv-m");
      dlg.dataset.testid = "validation-alert";
      const h = document.createElement("h2");
      h.id = "nx-dv-t";
      h.textContent = p.title;
      const body = document.createElement("div");
      body.className = "nx-dv-body";
      const ico = document.createElement("span");
      ico.className = "nx-dv-ico";
      ico.setAttribute("aria-hidden", "true");
      ico.textContent = kind.icon;
      const msg = document.createElement("div");
      msg.className = "nx-dv-msg";
      msg.id = "nx-dv-m";
      msg.textContent = kind.ask ? `${p.message}\n\n${kind.ask}` : p.message;
      body.append(ico, msg);
      const foot = document.createElement("div");
      foot.className = "nx-dv-foot";
      const done = (answer) => {
        trap.remove();
        resolve(answer);
      };
      const buttons = kind.buttons.map(([label, answer]) => {
        const b = document.createElement("button");
        b.type = "button";
        b.textContent = label;
        b.dataset.testid = "validation-" + label.toLowerCase();
        b.addEventListener("click", () => done(answer));
        foot.appendChild(b);
        return b;
      });
      dlg.append(h, body, foot);
      trap.appendChild(dlg);
      // The grid captures the pointer on pointerdown (selection drag), which would redirect this click.
      for (const t of ["pointerdown", "pointerup", "mousedown", "mouseup", "click"]) trap.addEventListener(t, (e) => e.stopPropagation());
      trap.addEventListener("keydown", (e) => {
        e.stopPropagation();
        if (e.key === "Escape") {
          e.preventDefault();
          done("cancel");
        } else if (e.key === "Tab") {
          const at = buttons.indexOf(sr.activeElement);
          e.preventDefault();
          buttons[(at + (e.shiftKey ? buttons.length - 1 : 1)) % buttons.length].focus();
        }
      });
      v.appendChild(trap);
      buttons[0].focus();
    });

  /** The engine refused a commit and left the editor open: ask, report, then answer it. `replay` repeats the refused commit. */
  const handlePending = async (p, replay) => {
    if (!p || showing) return;
    showing = true;
    let answer;
    try {
      if (!p.formula) fire(p.style === "stop" ? "blocked" : "warned", p);
      answer = await alertDialog(p);
    } finally {
      showing = false;
      // Back to the grid at once: the next key must not fall on a removed dialog.
      if (el._nxpTa) el._nxpTa.focus({ preventScroll: true });
    }
    try {
      await ask("validation-resolve", answer === "allow" ? "allow" : answer === "cancel" ? "cancel" : "retry");
      if (answer === "allow") {
        fire("accepted", p);
        await replay();
      } else if (answer === "cancel") {
        // The engine reverted the edit behind the grid's back: take a fresh frame and chrome.
        await replayCancel();
      }
    } catch (e) {
      fail("validation_alert", e);
    }
  };
  const replayCancel = async () => {
    const d = el._d;
    if (d._nxMutGen !== undefined) d._nxMutGen = (d._nxMutGen | 0) + 1;
    const r = await el.shellAction("ui");
    if (r && el._ch) applyChromePatch(el._ch, r);
    el._tick();
  };

  // A refused Enter/Tab comes back on the editorKey result; the answer replays that key.
  let wrapped = null;
  const wrapDoc = (d) => {
    if (!d || wrapped === d || typeof d.editorKey !== "function") return;
    wrapped = d;
    const orig = d.editorKey.bind(d);
    d.editorKey = async (ev, mac2) => {
      const res = await orig(ev, mac2);
      if (res && res.validation) void handlePending(res.validation, async () => {
        const r = await orig(ev, mac2);
        if (r && r.handled && el._ch) applyChromePatch(el._ch, r);
        el._tick();
      });
      schedule();
      return res;
    };
  };
  // Formula-bar commit and click-away refusals have no key to replay: peek after the action, replay the commit.
  const commitReplay = async () => {
    const r = await el.shellAction("formula-commit");
    if (r && el._ch) applyChromePatch(el._ch, r);
    el._tick();
  };
  const peek = async () => {
    if (!editable() || showing) return;
    let p;
    try {
      p = await ask("validation-pending");
    } catch (e) {
      fail("validation_pending", e);
      return;
    }
    if (p) void handlePending(p, commitReplay);
  };
  const origShell = el.shellAction.bind(el);
  el.shellAction = async (op, arg) => {
    const r = await origShell(op, arg);
    if (op === "formula-commit" && editable()) void peek();
    schedule();
    return r;
  };
  listen(v, "pointerup", () => {
    // A click-away commit is processed with the next event batch.
    setTimeout(() => void peek(), 60);
    schedule();
  });
  listen(v, "keyup", schedule);
  listen(v, "wheel", schedule, { passive: true });

  const mo = new MutationObserver(schedule);
  const watch = () => {
    if (el._r) mo.observe(el._r, { childList: true, subtree: true, attributes: true, attributeFilter: ["style", "class", "hidden"] });
    const layer = v.querySelector(".nx-sel-layer");
    if (layer) mo.observe(layer, { childList: true, subtree: true, attributes: true, attributeFilter: ["style", "class"] });
  };
  watch();
  wrapDoc(el.document);
  schedule();

  el._nxValDetach = () => {
    ac.abort();
    mo.disconnect();
    if (raf) cancelAnimationFrame(raf);
    el.shellAction = origShell;
    st.remove();
    btn.remove();
    list.remove();
    tip.remove();
    el._nxVal = 0;
  };
  // A document swap (reload, mode switch) re-attaches through ha.js: rewrap on the new document.
  el._nxValDoc = () => {
    wrapDoc(el.document);
    sig = "";
    cell = null;
    schedule();
  };
}
