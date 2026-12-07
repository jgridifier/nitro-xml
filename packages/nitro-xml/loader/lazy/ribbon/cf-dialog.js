// SPDX-License-Identifier: MIT
// Conditional Formatting rule dialog (#618): New Rule… and the value prompts of Highlight Cells Rules.
// One small modal in the lazy ribbon chunk. It only builds the command id; the engine owns the rule.
// Manage Rules (lazy/xlsx-cf-manager.js) opens this same form for New Rule… and Edit Rule…, prefilled from the engine's `spec`.
// TODO(#618): hover live preview on menu hover.

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");

export const CELL_OPS = [
  ["between", "between"],
  ["notBetween", "not between"],
  ["equal", "equal to"],
  ["notEqual", "not equal to"],
  ["greaterThan", "greater than"],
  ["lessThan", "less than"],
  ["greaterThanOrEqual", "greater than or equal to"],
  ["lessThanOrEqual", "less than or equal to"],
];
export const TEXT_OPS = [
  ["containsText", "containing"],
  ["notContainsText", "not containing"],
  ["beginsWith", "beginning with"],
  ["endsWith", "ending with"],
];
const STYLES = [
  ["light-red", "Light Red Fill with Dark Red Text"],
  ["yellow", "Yellow Fill with Dark Yellow Text"],
  ["green", "Green Fill with Dark Green Text"],
  ["red-fill", "Light Red Fill"],
  ["red-text", "Red Text"],
];
const opts = (list, sel) => list.map(([v, l]) => `<option value="${v}"${v === sel ? " selected" : ""}>${esc(l)}</option>`).join("");

/**
 * Open the dialog over `root`. `start` is a highlight kind (`greaterThan`, `containsText`, …) or
 * `"new"`; `presets` lists `[commandId, label]` for the preset families. `apply(id, extra)` runs the command; focus
 * returns to `opener`. `init` (Manage Rules > Edit Rule) is the engine's `spec` for the rule being edited: the form
 * opens on that rule and `extra` carries `{ stopIfTrue, keepStyle }` for a preset. `check(id, extra)` may answer
 * with an error text (a promise of one): the form then stays open and shows it, as Excel does.
 */
export function openCfDialog(root, start, presets, apply, opener, init, check) {
  root.querySelector(".cfd")?.remove();
  const isText = TEXT_OPS.some(([v]) => v === start);
  const initType = !init ? null : init.preset ? "preset" : init.kind === "expression" ? "formula" : TEXT_OPS.some(([v]) => v === init.kind) ? "text" : "cell";
  if (init) start = "new";
  const type = initType || (start === "new" ? "cell" : isText ? "text" : "cell");
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  const title = init ? "Edit Formatting Rule" : start === "new" ? "New Formatting Rule" : "Highlight Cells Rule";
  el.setAttribute("aria-label", title);
  el.dataset.testid = "cf-dialog";
  el.innerHTML = `<div class="cfd-b">
  <h2>${title}</h2>
  ${start === "new" ? `<label>Rule type<select data-f="type" data-testid="cf-type"><option value="cell">Format cells by value</option><option value="text">Format cells by specific text</option><option value="formula">Use a formula to determine which cells to format</option><option value="preset">Top/Bottom, duplicates, data bars, color scales, icon sets</option></select></label>` : `<input type="hidden" data-f="type" value="${type}">`}
  <div data-p="cell"><label>Format cells that are<select data-f="op" data-testid="cf-op">${opts(CELL_OPS, start)}</select></label>
    <label>Value<input data-f="v1" data-testid="cf-value" autocomplete="off" aria-describedby="cf-hint"></label>
    <label data-r="v2">and<input data-f="v2" data-testid="cf-value2" autocomplete="off"></label></div>
  <div data-p="text"><label>Format cells that contain<select data-f="top" data-testid="cf-text-op">${opts(TEXT_OPS, start)}</select></label>
    <label>Text<input data-f="tv" data-testid="cf-text" autocomplete="off"></label></div>
  <div data-p="formula"><label>Format values where this formula is true<input data-f="fx" data-testid="cf-formula" autocomplete="off" placeholder="=A1>0"></label></div>
  <div data-p="preset"><label>Rule<select data-f="preset" data-testid="cf-preset">${presets.map(([c, l]) => `<option value="${esc(c)}">${esc(l)}</option>`).join("")}</select></label></div>
  <div data-s><label>Format with<select data-f="style" data-testid="cf-style">${opts(init && init.style === "keep" ? [["keep", "Current format"], ...STYLES] : STYLES, init && init.style)}</select></label>
    <label class="cfd-chk"><input type="checkbox" data-f="stop" data-testid="cf-stop"> Stop if true</label></div>
  <p id="cf-hint" class="cfd-h" data-p="cell">A number, text, or a formula starting with =</p>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="cf-ok">OK</button><button type="button" data-a="cancel" data-testid="cf-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const f = (n) => el.querySelector(`[data-f=${n}]`);
  if (init) {
    f("type").value = initType;
    f("stop").checked = !!init.stopIfTrue;
    if (init.preset) f("preset").value = "home.cf-" + init.preset;
    else if (init.kind === "expression") f("fx").value = init.values[0];
    else if (initType === "text") {
      f("top").value = init.kind;
      f("tv").value = init.values[0];
    } else {
      f("op").value = init.kind;
      f("v1").value = init.values[0];
      f("v2").value = init.values[1] ?? "";
    }
  }
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const spec = () => {
    const t = f("type").value;
    const stopIfTrue = f("stop").checked;
    if (t === "preset") return { id: f("preset").value, extra: { stopIfTrue, keepStyle: !!(init && init.keepStyle) } };
    const style = f("style").value;
    if (t === "formula") {
      const fx = f("fx").value.trim();
      return fx ? { rule: { kind: "expression", values: [fx], style, stopIfTrue } } : null;
    }
    if (t === "text") {
      const text = f("tv").value;
      return text ? { rule: { kind: f("top").value, values: [text], style, stopIfTrue } } : null;
    }
    const op = f("op").value;
    const values = (op === "between" || op === "notBetween" ? [f("v1").value, f("v2").value] : [f("v1").value]).map((v) => v.trim());
    return values.every(Boolean) ? { rule: { kind: op, values, style, stopIfTrue } } : null;
  };
  const sync = () => {
    el.querySelector("[data-e]").textContent = "";
    const t = f("type").value;
    for (const p of el.querySelectorAll("[data-p]")) p.hidden = p.dataset.p !== t;
    // A preset brings its own format; editing one still offers Stop if true.
    el.querySelector("[data-s]").hidden = t === "preset" && !init;
    f("style").parentElement.hidden = t === "preset";
    const op = f("op").value;
    el.querySelector("[data-r=v2]").hidden = !(op === "between" || op === "notBetween");
    el.querySelector("[data-a=ok]").disabled = !spec();
  };
  const ok = async () => {
    const s = spec();
    if (!s) return;
    const id = s.id || "home.cf-rule:" + JSON.stringify(s.rule);
    if (check) {
      const bad = await check(id, s.extra);
      if (bad) {
        el.querySelector("[data-e]").textContent = bad;
        return;
      }
    }
    close();
    apply(id, s.extra);
  };
  el.addEventListener("input", sync);
  el.addEventListener("change", sync);
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "ok") ok();
    else if (a === "cancel") close();
  });
  // Keys typed here must not reach the sheet or the ribbon's own key handling.
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Tab") {
      // Keep Tab inside the form: whatever sits behind it is not reachable until it closes.
      const all = [...el.querySelectorAll("button,input,select")].filter((x) => !x.disabled && !x.closest("[hidden]"));
      const at = all.indexOf(e.target.closest?.("button,input,select") || e.target);
      const to = e.shiftKey ? (at <= 0 ? all.length - 1 : at - 1) : at === all.length - 1 ? 0 : at + 1;
      if (all.length) all[to].focus();
      e.preventDefault();
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
    else if (e.key === "Enter" && e.target.tagName !== "BUTTON") ok();
  });
  sync();
  (type === "text" ? f("tv") : start === "new" ? f("type") : f("v1")).focus();
}
