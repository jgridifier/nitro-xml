// SPDX-License-Identifier: MIT
// PowerPoint's Format Background (Design > Format Background, #1429): a solid colour for this slide or every slide,
// Hide background graphics, and Reset Background (the layout's background shows again). It only builds
// `design.background=<json>`; the engine owns the slide's p:bg and the refusal text, which stays in the dialog.

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {Element} [ch] the chrome element whose data-pbghide attribute says what the current slide hides
 */
export function openBackgroundDialog(root, apply, opener, ch) {
  root.querySelector(".cfd")?.remove();
  const hidden = ch?.querySelector("[data-pbghide]")?.dataset.pbghide === "1";
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", "Format Background");
  el.dataset.testid = "background-dialog";
  el.innerHTML = `<div class="cfd-b">
  <h2>Format Background</h2>
  <label>Solid fill color<input type="color" value="#ffffff" data-k="color" data-testid="bg-color"></label>
  <label><input type="checkbox" data-k="hide" data-testid="bg-hide"${hidden ? " checked" : ""}> Hide background graphics</label>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="slide" data-testid="bg-apply">Apply</button><button type="button" data-a="all" data-testid="bg-apply-all">Apply to All</button><button type="button" data-a="reset" data-testid="bg-reset">Reset Background</button><button type="button" data-a="cancel" data-testid="bg-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const color = el.querySelector('[data-k="color"]');
  const hide = el.querySelector('[data-k="hide"]');
  const err = el.querySelector("[data-e]");
  // Only what was changed is sent: a slide whose colour was left alone keeps its own background.
  let picked = false;
  color.addEventListener("input", () => (picked = true));
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const go = async (a) => {
    const args = a === "reset" ? { reset: true } : { applyTo: a };
    if (a !== "reset" && picked) args.color = color.value.replace("#", "").toUpperCase();
    if (hide.checked !== hidden || a === "all") args.hideGraphics = hide.checked;
    if (a !== "reset" && !picked && args.hideGraphics === undefined) return close();
    try {
      await apply("design.background=" + JSON.stringify(args));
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
    else if (a) go(a);
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  });
  color.focus();
}
