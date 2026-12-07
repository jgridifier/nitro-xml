// SPDX-License-Identifier: MIT
/**
 * Home > Conditional Formatting > Manage Rules…: Excel's Rules Manager. The engine owns every rule (`host-cf-rules`
 * lists them, `host-cf-describe` words and swatches a rule being edited, `updateCfRule` / `deleteCfRule` /
 * `moveCfRule` / `setCfRuleRange` / `addConditionalFormat` change them); this file keeps a working copy that only
 * Apply and OK send, so Cancel discards. New Rule… and Edit Rule… reuse the New Rule form (ribbon/cf-dialog.js).
 * Lazy: imported by `xlsx-rules.js` the first time the command runs.
 */
import { hostAction } from "./autofilter.js";
import { openCfDialog } from "./ribbon/cf-dialog.js";
import { CF_PRESETS } from "./ribbon/commands.js";
import { cleanMessage, edited, openDialog, runEdit } from "./xlsx-dialog-kit.js";

const STYLE = `
.xg-cm .list{max-height:min(320px,45vh);overflow:auto;border:1px solid var(--bd,var(--nx-border,#c8c6c4))}
.xg-cm table{width:100%;border-collapse:collapse}
.xg-cm th{position:sticky;top:0;text-align:left;font-weight:600;padding:3px 6px;background:var(--nx-bg-subtle,var(--bg,#f3f2f1));border-bottom:1px solid var(--bd,var(--nx-border,#c8c6c4))}
.xg-cm td{padding:3px 6px;vertical-align:middle}
.xg-cm tbody tr{cursor:default;transition:background-color var(--d1,var(--nx-dur-1,80ms)) linear}
.xg-cm tbody tr[aria-selected=true]{background:var(--sel,var(--nx-sel,color-mix(in srgb,var(--nx-accent,#107c41) 14%,transparent)))}
.xg-cm .sw{display:inline-block;min-width:96px;padding:1px 6px;border:1px solid var(--bd,var(--nx-border,#c8c6c4));text-align:center;white-space:nowrap}
.xg-cm td.rule{max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.xg-cm td input.ap{width:100%;min-width:90px}
.xg-cm .show{display:flex;align-items:center;gap:8px}
.xg-cm .show select{width:auto}
.xg-cm tr[data-pending] td.rule::after{content:" *";color:var(--acc,var(--nx-accent,#107c41))}
.xg-cm .empty{padding:14px;text-align:center;color:var(--mut,var(--nx-ink-muted,#605e5c))}
`;

const HEX = /^#[0-9a-f]{6}$/i;
const colN = (s) => [...s].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0);

/** `A1`, `A1:B2`, `A:B` or `3:5` as `[c0, r0, c1, r1]` (a missing side spans the sheet), or null. */
function bounds(text) {
  const parts = text.replace(/\$/g, "").toUpperCase().split(":");
  if (parts.length > 2) return null;
  const side = (x) => {
    const m = /^([A-Z]{0,3})(\d{0,7})$/.exec(x);
    return m && (m[1] || m[2]) ? [m[1] ? colN(m[1]) : null, m[2] ? Number(m[2]) : null] : null;
  };
  const a = side(parts[0]);
  const b = parts.length === 2 ? side(parts[1]) : a;
  if (!a || !b) return null;
  const lo = (x, y, d) => Math.min(x ?? d, y ?? d);
  const hi = (x, y, d) => Math.max(x ?? d, y ?? d);
  return [lo(a[0], b[0], 1), lo(a[1], b[1], 1), hi(a[0], b[0], 16384), hi(a[1], b[1], 1048576)];
}

/** True when any part of the `sqref` touches any part of `sel`. */
function touches(sqref, sel) {
  const boxes = (t) => t.split(/\s+/).filter(Boolean).map(bounds);
  const mine = boxes(sqref);
  const theirs = boxes(sel);
  // A box the page cannot read is kept in the list rather than hidden.
  if (mine.includes(null) || theirs.includes(null)) return true;
  return mine.some((a) => theirs.some((b) => a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]));
}

/** The rule spec a New Rule form answer stands for. */
const specOf = (id, extra) =>
  id.startsWith("home.cf-rule:") ? JSON.parse(id.slice("home.cf-rule:".length)) : { preset: id.slice("home.cf-".length), stopIfTrue: !!extra.stopIfTrue, keepStyle: !!extra.keepStyle };

const asJson = (r) => (typeof r === "string" ? JSON.parse(r) : r);

/** Open the manager for the active sheet. Resolves when it closes. */
export async function open(el) {
  const first = asJson(await hostAction(el, "host-cf-rules", JSON.stringify({ scope: "sheet" })));
  const sheet = first.activeSheet;
  const selection = first.selection;
  const sr = el.shadowRoot;
  if (!sr.querySelector("style[data-xg-cm]")) {
    const st = document.createElement("style");
    st.dataset.xgCm = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
  const { dlg, done } = openDialog(el, {
    testid: "cf-manager",
    title: "Conditional Formatting Rules Manager",
    html: `
    <div class="show"><label for="xg-cm-scope">Show formatting rules for:</label>
      <select id="xg-cm-scope" data-m="scope" data-testid="cfm-scope"><option value="selection">Current Selection</option><option value="sheet">This Worksheet</option></select></div>
    <div class="bar" role="toolbar" aria-label="Rule actions">
      <button type="button" data-m="new" data-testid="cfm-new">New Rule…</button>
      <button type="button" data-m="edit" data-testid="cfm-edit">Edit Rule…</button>
      <button type="button" data-m="del" data-testid="cfm-delete">Delete Rule</button>
      <button type="button" data-m="dup" data-testid="cfm-duplicate">Duplicate Rule</button>
      <button type="button" data-m="up" data-testid="cfm-up" aria-label="Move Up">▲ Move Up</button>
      <button type="button" data-m="down" data-testid="cfm-down" aria-label="Move Down">▼ Move Down</button>
    </div>
    <div class="list"><table role="grid" aria-label="Conditional formatting rules" data-testid="cfm-list">
      <thead><tr><th scope="col">Rule (applied in the order shown)</th><th scope="col">Format</th><th scope="col">Applies to</th><th scope="col">Stop If True</th></tr></thead><tbody></tbody></table></div>
    <p class="err" role="alert" data-m="err" data-testid="cfm-error"></p>
    <div class="foot"><button type="button" class="ok" data-m="ok" data-testid="cfm-ok">OK</button><button type="button" data-m="cancel" data-testid="cfm-cancel">Cancel</button><button type="button" data-m="apply" data-testid="cfm-apply">Apply</button></div>`,
  });
  dlg.classList.add("xg-cm");
  const q = (k) => dlg.querySelector(`[data-m=${k}]`);
  const body = dlg.querySelector("tbody");
  const err = q("err");
  const presets = CF_PRESETS.filter((x) => !x.cf && !/^home\.cf-(clear|manage)/.test(x.c)).map((x) => [x.c, x.l]);

  let rows = []; // the working copy, in priority order, highest first
  let gone = []; // original rules deleted here
  let at = 0; // selected row
  let serial = 0;
  let scope = "selection";

  const original = (r, i) => ({
    key: serial++,
    id: r.id,
    orig: { idx: i, sqref: r.sqref, stop: r.stopIfTrue },
    spec: r.spec,
    specDirty: false,
    sqref: r.sqref,
    stop: r.stopIfTrue,
    summary: r.summary,
    preview: r.preview,
    editable: r.editable,
    locked: r.locked,
  });
  const load = async () => {
    const d = asJson(await hostAction(el, "host-cf-rules", JSON.stringify({ sheet })));
    rows = d.rules.map(original);
    gone = [];
    at = Math.min(at, Math.max(rows.length - 1, 0));
  };
  const pending = (r) => !r.orig || r.specDirty || r.sqref !== r.orig.sqref || r.stop !== r.orig.stop;
  const reordered = () => {
    const o = rows.filter((r) => r.orig).map((r) => r.orig.idx);
    return o.some((v, i) => i > 0 && v < o[i - 1]);
  };
  const dirty = () => gone.length > 0 || rows.some(pending) || reordered();
  const shown = () => rows.filter((r) => scope === "sheet" || touches(r.sqref, selection));

  const swatch = (p) => {
    const s = document.createElement("span");
    s.className = "sw";
    const hex = (c) => (HEX.test(c || "") ? c : null);
    if (p.kind === "format") {
      s.textContent = "AaBbCcYyZz";
      if (hex(p.fill)) s.style.background = p.fill;
      if (hex(p.color)) s.style.color = p.color;
      if (p.bold) s.style.fontWeight = "700";
      if (p.italic) s.style.fontStyle = "italic";
      s.style.textDecoration = [p.strike && "line-through", p.underline && "underline"].filter(Boolean).join(" ") || "none";
      if (p.border) s.style.borderColor = "currentColor";
    } else if (p.kind === "colorScale") {
      s.textContent = " ";
      const c = (p.colors || []).filter(hex);
      if (c.length > 1) s.style.background = `linear-gradient(to right,${c.join(",")})`;
    } else if (p.kind === "dataBar") {
      s.textContent = " ";
      if (hex(p.color)) s.style.background = `linear-gradient(to right,${p.color} 70%,transparent 70%)`;
    } else if (p.kind === "iconSet") {
      s.textContent = "▲ ■ ▼";
      s.title = p.name;
    } else {
      s.textContent = "No format set";
    }
    return s;
  };

  const render = () => {
    const list = shown();
    if (!list.includes(rows[at])) at = rows.indexOf(list[0]);
    body.replaceChildren();
    if (!list.length) {
      const tr = document.createElement("tr");
      const td = document.createElement("td");
      td.colSpan = 4;
      td.className = "empty";
      td.textContent = scope === "sheet" ? "This worksheet has no conditional formatting rules." : "No rules apply to the current selection.";
      tr.append(td);
      body.append(tr);
    }
    list.forEach((r, vi) => {
      const tr = document.createElement("tr");
      tr.tabIndex = rows[at] === r ? 0 : -1;
      tr.setAttribute("aria-selected", String(rows[at] === r));
      tr.dataset.testid = "cfm-row";
      tr.dataset.key = String(r.key);
      if (pending(r)) tr.dataset.pending = "";
      tr.setAttribute("aria-label", `${r.summary}, applies to ${r.sqref}${r.stop ? ", stop if true" : ""}`);
      const tdRule = document.createElement("td");
      tdRule.className = "rule";
      tdRule.textContent = r.summary;
      tdRule.title = r.summary;
      const tdFmt = document.createElement("td");
      tdFmt.append(swatch(r.preview));
      const tdAp = document.createElement("td");
      const ap = document.createElement("input");
      ap.className = "ap";
      ap.value = r.sqref;
      ap.disabled = r.locked;
      ap.setAttribute("aria-label", `Applies to, rule ${vi + 1}`);
      ap.dataset.testid = "cfm-applies";
      ap.addEventListener("change", () => {
        r.sqref = ap.value.trim();
        err.textContent = "";
        render();
        sync();
      });
      tdAp.append(ap);
      const tdStop = document.createElement("td");
      const st = document.createElement("input");
      st.type = "checkbox";
      st.checked = r.stop;
      st.disabled = r.locked;
      st.setAttribute("aria-label", `Stop if true, rule ${vi + 1}`);
      st.dataset.testid = "cfm-stop";
      st.addEventListener("change", () => {
        r.stop = st.checked;
        if (r.spec) r.spec = { ...r.spec, stopIfTrue: r.stop };
        sync();
      });
      tdStop.append(st);
      tr.append(tdRule, tdFmt, tdAp, tdStop);
      tr.addEventListener("pointerdown", () => {
        if (rows[at] !== r) {
          at = rows.indexOf(r);
          for (const x of body.children) x.setAttribute("aria-selected", String(x === tr)), (x.tabIndex = x === tr ? 0 : -1);
          sync();
        }
      });
      body.append(tr);
    });
    sync();
  };

  /** Button states follow the selected rule. */
  const sync = () => {
    const list = shown();
    const r = rows[at];
    const vi = list.indexOf(r);
    q("new").disabled = false;
    q("edit").disabled = !r || !r.editable;
    q("edit").title = r && !r.editable ? (r.locked ? "This data bar uses Excel 2010 options; edit it in Excel." : "This rule type is edited in Excel.") : "";
    q("del").disabled = !r || r.locked;
    q("dup").disabled = !r || !r.editable || !r.spec || r.spec.style === "keep" || r.spec.keepStyle === true;
    q("dup").title = r && r.editable && r.spec && (r.spec.style === "keep" || r.spec.keepStyle) ? "This rule has a custom format that a copy cannot carry yet." : "";
    q("up").disabled = !r || vi < 1;
    q("down").disabled = !r || vi < 0 || vi >= list.length - 1;
    const d = dirty();
    q("apply").disabled = !d;
  };

  const focusRow = () => body.querySelector("tr[aria-selected=true]")?.focus();

  const describe = async (spec, id) => asJson(await hostAction(el, "host-cf-describe", JSON.stringify({ sheet, rule: spec, id })));
  const check = (r) => async (cid, extra) => {
    try {
      await describe(specOf(cid, extra || {}), r && r.orig ? r.id : undefined);
      return "";
    } catch (e) {
      return cleanMessage(e);
    }
  };

  const newRule = (opener) =>
    openCfDialog(
      dlg,
      "new",
      presets,
      async (cid, extra) => {
        const spec = specOf(cid, extra || {});
        const d = await describe(spec);
        const row = { key: serial++, id: null, orig: null, spec: { ...spec, stopIfTrue: d.stopIfTrue }, specDirty: true, sqref: selection, stop: d.stopIfTrue, summary: d.summary, preview: d.preview, editable: true, locked: false };
        rows.unshift(row);
        at = 0;
        render();
        focusRow();
      },
      opener,
      undefined,
      check(null),
    );

  const editRule = (opener) => {
    const r = rows[at];
    if (!r || !r.editable) return;
    openCfDialog(
      dlg,
      "new",
      presets,
      async (cid, extra) => {
        const spec = specOf(cid, extra || {});
        const d = await describe(spec, r.orig ? r.id : undefined);
        r.spec = { ...spec, stopIfTrue: d.stopIfTrue };
        r.specDirty = true;
        r.stop = d.stopIfTrue;
        r.summary = d.summary;
        r.preview = d.preview;
        render();
        focusRow();
      },
      opener,
      r.spec,
      check(r),
    );
  };

  const move = (dir) => {
    const list = shown();
    const vi = list.indexOf(rows[at]);
    const other = list[vi + dir];
    if (!other) return;
    const a = at;
    const b = rows.indexOf(other);
    [rows[a], rows[b]] = [rows[b], rows[a]];
    at = b;
    render();
    q(dir < 0 ? "up" : "down").disabled ? focusRow() : q(dir < 0 ? "up" : "down").focus();
  };

  const remove = () => {
    const r = rows[at];
    if (!r || r.locked) return;
    if (r.orig) gone.push(r);
    rows.splice(at, 1);
    at = Math.min(at, rows.length - 1);
    render();
    focusRow();
  };

  const duplicate = () => {
    const r = rows[at];
    if (!r || q("dup").disabled) return;
    const copy = { ...r, key: serial++, id: null, orig: null, specDirty: true, spec: { ...r.spec } };
    rows.splice(at + 1, 0, copy);
    at += 1;
    render();
    focusRow();
  };

  /** Send the working copy to the engine, one command at a time, then re-read what the sheet now has. */
  const apply = async () => {
    err.textContent = "";
    const cmd = (c) => runEdit(el, { sheet, ...c });
    const fresh = async () => asJson(await hostAction(el, "host-cf-rules", JSON.stringify({ sheet }))).rules;
    try {
      const keep = rows.filter((r) => r.orig).sort((a, b) => a.orig.idx - b.orig.idx);
      for (const r of keep) {
        if (r.specDirty || r.stop !== r.orig.stop) {
          const rule = r.specDirty ? { ...r.spec, stopIfTrue: r.stop } : { stopIfTrue: r.stop };
          await cmd({ command: "updateCfRule", id: (await fresh())[r.orig.idx].id, rule });
        }
        if (r.sqref !== r.orig.sqref) await cmd({ command: "setCfRuleRange", id: (await fresh())[r.orig.idx].id, sqref: r.sqref });
      }
      for (const r of [...gone].sort((a, b) => b.orig.idx - a.orig.idx)) await cmd({ command: "deleteCfRule", id: (await fresh())[r.orig.idx].id });
      const added = rows.filter((r) => !r.orig);
      for (const r of added) {
        await cmd(r.spec.preset ? { command: "addConditionalFormat", range: r.sqref, preset: r.spec.preset } : { command: "addConditionalFormat", range: r.sqref, rule: r.spec });
        if (r.spec.preset && r.stop) {
          const all = await fresh();
          await cmd({ command: "updateCfRule", id: all[all.length - 1].id, rule: { stopIfTrue: true } });
        }
      }
      // The engine now lists the kept rules in their old order, then the added ones; bubble each row up to its place.
      const have = [...keep, ...added].map((r) => r.key);
      const want = rows.map((r) => r.key);
      for (let i = 0; i < want.length; i++) {
        let p = have.indexOf(want[i]);
        while (p > i) {
          await cmd({ command: "moveCfRule", id: (await fresh())[p].id, direction: "up" });
          [have[p - 1], have[p]] = [have[p], have[p - 1]];
          p--;
        }
      }
      edited(el);
      await load();
      render();
      return true;
    } catch (e) {
      err.textContent = cleanMessage(e);
      // Some commands may have run: show what the sheet has now rather than a stale copy.
      edited(el);
      await load().catch(() => {});
      render();
      return false;
    }
  };

  dlg.addEventListener("click", async (e) => {
    const b = e.target.closest?.("button[data-m]");
    if (!b || b.disabled || !dlg.contains(b)) return;
    const k = b.dataset.m;
    if (k === "new") newRule(b);
    else if (k === "edit") editRule(b);
    else if (k === "del") remove();
    else if (k === "dup") duplicate();
    else if (k === "up") move(-1);
    else if (k === "down") move(1);
    else if (k === "cancel") dlg.close();
    else if (k === "apply") {
      b.disabled = true;
      await apply();
    } else if (k === "ok") {
      if (!dirty() || (await apply())) dlg.close();
    }
  });
  q("scope").addEventListener("change", () => {
    scope = q("scope").value;
    render();
  });
  body.addEventListener("keydown", (e) => {
    if (e.target.tagName === "INPUT" || e.altKey || e.ctrlKey || e.metaKey) return;
    const list = shown();
    const vi = list.indexOf(rows[at]);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const next = list[vi + (e.key === "ArrowDown" ? 1 : -1)];
      if (next) {
        at = rows.indexOf(next);
        render();
        focusRow();
      }
      e.preventDefault();
    } else if (e.key === "Delete") {
      remove();
      e.preventDefault();
    } else if (e.key === "Enter") {
      editRule(q("edit"));
      e.preventDefault();
    }
  });

  rows = first.rules.map(original);
  render();
  q("new").focus();
  await done;
}
