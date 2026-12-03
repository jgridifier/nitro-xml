// SPDX-License-Identifier: MIT
// Conditional Formatting rule dialog (#618): New Rule… and the value prompts of Highlight Cells Rules.
// One small modal in the lazy ribbon chunk. It only builds the command id; the engine owns the rule.
// TODO(#618): hover live preview on menu hover, and Manage Rules (list/edit/delete/reorder) — out of scope for this slice.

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
 * `"new"`; `presets` lists `[commandId, label]` for the preset families. `apply(id)` runs the command; focus returns to `opener`.
 */
export function openCfDialog(root, start, presets, apply, opener) {
  root.querySelector(".cfd")?.remove();
  const isText = TEXT_OPS.some(([v]) => v === start);
  const type = start === "new" ? "cell" : isText ? "text" : "cell";
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", start === "new" ? "New Formatting Rule" : "Highlight Cells Rule");
  el.dataset.testid = "cf-dialog";
  el.innerHTML = `<div class="cfd-b">
  <h2>${start === "new" ? "New Formatting Rule" : "Highlight Cells Rule"}</h2>
  ${start === "new" ? `<label>Rule type<select data-f="type" data-testid="cf-type"><option value="cell">Format cells by value</option><option value="text">Format cells by specific text</option><option value="preset">Top/Bottom, duplicates, data bars, color scales, icon sets</option></select></label>` : `<input type="hidden" data-f="type" value="${type}">`}
  <div data-p="cell"><label>Format cells that are<select data-f="op" data-testid="cf-op">${opts(CELL_OPS, start)}</select></label>
    <label>Value<input data-f="v1" data-testid="cf-value" autocomplete="off" aria-describedby="cf-hint"></label>
    <label data-r="v2">and<input data-f="v2" data-testid="cf-value2" autocomplete="off"></label></div>
  <div data-p="text"><label>Format cells that contain<select data-f="top" data-testid="cf-text-op">${opts(TEXT_OPS, start)}</select></label>
    <label>Text<input data-f="tv" data-testid="cf-text" autocomplete="off"></label></div>
  <div data-p="preset"><label>Rule<select data-f="preset" data-testid="cf-preset">${presets.map(([c, l]) => `<option value="${esc(c)}">${esc(l)}</option>`).join("")}</select></label></div>
  <div data-s><label>Format with<select data-f="style" data-testid="cf-style">${opts(STYLES)}</select></label>
    <label class="cfd-chk"><input type="checkbox" data-f="stop" data-testid="cf-stop"> Stop if true</label></div>
  <p id="cf-hint" class="cfd-h" data-p="cell">A number, text, or a formula starting with =</p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="cf-ok">OK</button><button type="button" data-a="cancel" data-testid="cf-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const f = (n) => el.querySelector(`[data-f=${n}]`);
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const spec = () => {
    const t = f("type").value;
    if (t === "preset") return { id: f("preset").value };
    const style = f("style").value;
    const stopIfTrue = f("stop").checked;
    if (t === "text") {
      const text = f("tv").value;
      return text ? { rule: { kind: f("top").value, values: [text], style, stopIfTrue } } : null;
    }
    const op = f("op").value;
    const values = (op === "between" || op === "notBetween" ? [f("v1").value, f("v2").value] : [f("v1").value]).map((v) => v.trim());
    return values.every(Boolean) ? { rule: { kind: op, values, style, stopIfTrue } } : null;
  };
  const sync = () => {
    const t = f("type").value;
    for (const p of el.querySelectorAll("[data-p]")) p.hidden = p.dataset.p !== t;
    el.querySelector("[data-s]").hidden = t === "preset";
    const op = f("op").value;
    el.querySelector("[data-r=v2]").hidden = !(op === "between" || op === "notBetween");
    el.querySelector("[data-a=ok]").disabled = !spec();
  };
  const ok = () => {
    const s = spec();
    if (!s) return;
    close();
    apply(s.id || "home.cf-rule:" + JSON.stringify(s.rule));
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
    if (e.key === "Escape") close();
    else if (e.key === "Enter" && e.target.tagName !== "BUTTON") ok();
  });
  sync();
  (type === "text" ? f("tv") : start === "new" ? f("type") : f("v1")).focus();
}
