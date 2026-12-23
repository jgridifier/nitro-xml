// SPDX-License-Identifier: MIT
// PowerPoint's Format Background (Design > Format Background, #1429): a solid colour, a gradient of a colour or a
// picture for this slide or every slide, Hide background graphics, and Reset Background (the layout's background shows
// again). It only builds
// `design.background=<json>`; the engine owns the slide's p:bg and the refusal text, which stays in the dialog.

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {Element} [ch] the chrome element whose data-pbghide attribute says what the current slide hides
 */
const DIRECTIONS = [
  ["down", "Linear Down"],
  ["up", "Linear Up"],
  ["right", "Linear Right"],
  ["left", "Linear Left"],
  ["diagonal-top-left", "Linear Diagonal - Top Left to Bottom Right"],
  ["diagonal-top-right", "Linear Diagonal - Top Right to Bottom Left"],
  ["diagonal-bottom-left", "Linear Diagonal - Bottom Left to Top Right"],
  ["diagonal-bottom-right", "Linear Diagonal - Bottom Right to Top Left"],
  ["center", "From Center"],
];
const GRADIENTS = ["light", "dark"].flatMap((v) => DIRECTIONS.map(([d, l]) => [`${v}-${d}`, `${v === "light" ? "Light" : "Dark"}: ${l}`]));

/** The file's bytes as base64 (the engine sniffs and refuses what is not an image). */
const base64 = (file) =>
  new Promise((ok, no) => {
    const r = new FileReader();
    r.onload = () => ok(String(r.result).slice(String(r.result).indexOf(",") + 1));
    r.onerror = () => no(r.error);
    r.readAsDataURL(file);
  });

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
  <label>Fill<select data-k="fill" data-testid="bg-fill"><option value="solid">Solid fill</option><option value="gradient">Gradient fill</option><option value="picture">Picture fill</option></select></label>
  <label data-r="color"><span data-l>Color</span><input type="color" value="#ffffff" data-k="color" data-testid="bg-color"></label>
  <label data-r="gradient" hidden>Preset gradient<select data-k="gradient" data-testid="bg-gradient">${GRADIENTS.map(([v, l]) => `<option value="${v}">${l}</option>`).join("")}</select></label>
  <label data-r="picture" hidden>Picture<input type="file" accept="image/png,image/jpeg,image/gif,image/bmp,.png,.jpg,.jpeg,.gif,.bmp" data-k="picture" data-testid="bg-picture"></label>
  <label><input type="checkbox" data-k="hide" data-testid="bg-hide"${hidden ? " checked" : ""}> Hide background graphics</label>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="slide" data-testid="bg-apply">Apply</button><button type="button" data-a="all" data-testid="bg-apply-all">Apply to All</button><button type="button" data-a="reset" data-testid="bg-reset">Reset Background</button><button type="button" data-a="cancel" data-testid="bg-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const fill = el.querySelector('[data-k="fill"]');
  const gradient = el.querySelector('[data-k="gradient"]');
  const picture = el.querySelector('[data-k="picture"]');
  const row = (k) => el.querySelector(`[data-r="${k}"]`);
  fill.addEventListener("change", () => {
    row("color").hidden = fill.value === "picture";
    row("gradient").hidden = fill.value !== "gradient";
    row("picture").hidden = fill.value !== "picture";
  });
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
    const mode = a === "reset" ? "" : fill.value;
    // A gradient of the colour picked, or of the theme's Accent 1 when none was.
    if (mode !== "picture" && a !== "reset" && picked) args.color = color.value.replace("#", "").toUpperCase();
    if (mode === "gradient") args.gradient = gradient.value;
    if (hide.checked !== hidden || a === "all") args.hideGraphics = hide.checked;
    if (mode === "solid" && !picked && args.hideGraphics === undefined) return close();
    try {
      if (mode === "picture") {
        const file = picture.files && picture.files[0];
        if (!file) {
          err.textContent = "Choose a picture file.";
          return picture.focus();
        }
        args.data = await base64(file);
      }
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
