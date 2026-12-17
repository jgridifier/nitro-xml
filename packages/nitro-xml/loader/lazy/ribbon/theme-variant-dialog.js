// SPDX-License-Identifier: MIT
// PowerPoint's Customize Colors and Customize Fonts (Design > Variants, #1429). It only builds `design.colors=<json>` or
// `design.fonts=<json>`; the engine rewrites the deck's theme and owns the refusal text, which stays in the dialog.

import { COLOR_SLOTS, FONT_SCHEMES } from "./theme-variants.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {Element} [ch] the chrome element: data-ptheme (Background 1 .. Accent 6) and data-pthf (font scheme name)
 * @param {"colors"|"fonts"} kind which dialog
 */
export function openThemeVariantDialog(root, apply, opener, ch, kind) {
  root.querySelector(".cfd")?.remove();
  const span = ch?.querySelector("[data-ptheme]");
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  const colors = kind === "colors";
  const title = colors ? "Create New Theme Colors" : "Create New Theme Fonts";
  el.setAttribute("aria-label", title);
  el.dataset.testid = colors ? "theme-colors-dialog" : "theme-fonts-dialog";
  let fields;
  if (colors) {
    // data-ptheme lists bg1, tx1, bg2, tx2, accent1..accent6: the slots the deck's map shows for lt1, dk1, lt2, dk2, ...
    const have = (span?.dataset.ptheme || "").split(",");
    const now = { lt1: have[0], dk1: have[1], lt2: have[2], dk2: have[3] };
    for (let i = 1; i <= 6; i++) now["accent" + i] = have[3 + i];
    Object.assign(now, { hlink: now.hlink || "0563C1", folHlink: now.folHlink || "954F72" });
    fields = COLOR_SLOTS.map(
      ([slot, label]) =>
        `<label>${label}<input type="color" value="#${/^[0-9A-Fa-f]{6}$/.test(now[slot] || "") ? now[slot] : "000000"}" data-k="${slot}" data-testid="tc-${slot}"></label>`,
    ).join("");
  } else {
    const cur = FONT_SCHEMES.find((f) => f[0] === span?.dataset.pthf) || FONT_SCHEMES[0];
    fields = `<label>Heading font<input type="text" maxlength="31" value="${esc(cur[1])}" data-k="heading" data-testid="tf-heading"></label>
  <label>Body font<input type="text" maxlength="31" value="${esc(cur[2])}" data-k="body" data-testid="tf-body"></label>`;
  }
  el.innerHTML = `<div class="cfd-b">
  <h2>${title}</h2>${fields}
  <label>Name<input type="text" value="Custom 1" data-k="name" data-testid="tv-name"></label>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="save" data-testid="tv-save">Save</button><button type="button" data-a="cancel" data-testid="tv-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const err = el.querySelector("[data-e]");
  const val = (k) => el.querySelector(`[data-k="${k}"]`).value;
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const save = async () => {
    const args = colors
      ? { colors: Object.fromEntries(COLOR_SLOTS.map(([slot]) => [slot, val(slot)])), name: val("name") }
      : { heading: val("heading"), body: val("body"), name: val("name") };
    try {
      await apply((colors ? "design.colors=" : "design.fonts=") + JSON.stringify(args));
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "cancel") close();
    else if (a === "save") save();
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  });
  el.querySelector("input")?.focus();
}
