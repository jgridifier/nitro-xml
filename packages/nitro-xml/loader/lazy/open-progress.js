// SPDX-License-Identifier: MIT
/**
 * Progressive-open signals (lazy; off the eager budget, #737).
 *
 * An editable xlsx paints its first grid from the viewport view while the worker keeps
 * materialising the whole workbook. This module names the two points of that timeline for hosts
 * (`nitro-progress` events, `detail.phase`: `first-paint`, then `parse-complete`) and refuses
 * edits in between with a visible read-only hint instead of dropping them.
 */

const HINT = "Opening… read-only until the file finishes loading";
const CSS =
  ".nx-hint{position:absolute;left:50%;bottom:8px;transform:translateX(-50%);z-index:8;" +
  "padding:4px 10px;border:1px solid var(--nx-border,currentColor);border-radius:var(--nx-radius,3px);" +
  "background:var(--nx-bg-subtle,Canvas);color:var(--nx-ink,CanvasText);font:var(--nx-text-sm,12px) var(--nx-font-sans,system-ui,sans-serif);" +
  "pointer-events:none}.nx-hint[hidden]{display:none}";

function hostOf(doc) {
  const root = doc && doc._root && doc._root.getRootNode && doc._root.getRootNode();
  return root && root.host ? root.host : null;
}

export function emit(doc, phase) {
  const el = hostOf(doc);
  if (el) el.dispatchEvent(new CustomEvent("nitro-progress", { detail: { phase }, bubbles: true, composed: true }));
}

/** True while an editable document is still materialising (worker `er` not seen yet). */
export function notReady(doc) {
  return !!doc._eR;
}

/** Show the read-only hint; it hides itself when parse completes. */
export function showHint(doc) {
  const el = hostOf(doc);
  const root = el && el.shadowRoot;
  if (!root) return;
  let node = root.querySelector(".nx-hint");
  if (!node) {
    const style = document.createElement("style");
    style.textContent = CSS;
    root.appendChild(style);
    node = document.createElement("div");
    node.className = "nx-hint";
    node.setAttribute("role", "status");
    node.dataset.testid = "readonly-hint";
    node.textContent = HINT;
    root.appendChild(node);
  }
  node.hidden = false;
}

export function hideHint(doc) {
  const el = hostOf(doc);
  const node = el && el.shadowRoot && el.shadowRoot.querySelector(".nx-hint");
  if (node) node.hidden = true;
}

export function notReadyError() {
  return Object.assign(new Error(HINT), { code: "edit_not_ready" });
}

/** Keys that would change the document; navigation keys stay live during parse. */
export function isEditKey(ev) {
  if (!ev) return false;
  const k = ev.key || "";
  if (ev.ctrlKey || ev.metaKey) return /^[xv]$/i.test(k);
  return [...k].length === 1 || k === "Backspace" || k === "Delete" || k === "F2";
}
