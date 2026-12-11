// SPDX-License-Identifier: MIT
// Character Spacing > More Spacing…: a small modal asking for a spacing in points.
// It only builds the command id (`home.char-spacing=<pt>`); the engine validates the value and owns the refusal text.

/**
 * Open the dialog over `root`. `apply(id)` runs the command (a promise); focus returns to `opener` on close.
 * A refusal from the engine stays in the dialog as text and the form remains open.
 */
export function openSpacingDialog(root, apply, opener) {
  root.querySelector(".cfd")?.remove();
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", "Character Spacing");
  el.dataset.testid = "spacing-dialog";
  el.innerHTML = `<div class="cfd-b">
  <h2>Character Spacing</h2>
  <label>Spacing (pt)<input type="number" step="0.1" value="0" data-testid="spacing-value" autocomplete="off"></label>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="spacing-ok">OK</button><button type="button" data-a="cancel" data-testid="spacing-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const input = el.querySelector("input");
  const err = el.querySelector("[data-e]");
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const ok = async () => {
    const v = input.value.trim();
    if (!v) return;
    try {
      await apply("home.char-spacing=" + v);
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "ok") ok();
    else if (a === "cancel") close();
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.tagName !== "BUTTON") ok();
  });
  input.focus();
  input.select();
}
