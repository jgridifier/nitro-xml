// SPDX-License-Identifier: MIT
// PowerPoint's Slide Size (Design > Slide Size, #1429). A preset (Standard 4:3, Widescreen 16:9) asks only how the
// content follows: Maximize fills the new slide, Ensure Fit keeps everything on it. Custom Slide Size also takes a
// width and height in inches. It only builds `design.slide-size=<json>`; the engine scales the deck and owns the
// refusal text, which stays in the dialog.

const PRESETS = [
  ["16:9", "Widescreen", 13.333, 7.5],
  ["4:3", "Standard (4:3)", 10, 7.5],
  ["16:10", "On-screen Show (16:10)", 12, 7.5],
  ["a4", "A4 Paper", 10.833, 7.5],
  ["letter", "Letter Paper", 10, 7.5],
];

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {Element} [ch] the chrome element whose data-pssw / data-pssh give the deck's size in inches
 * @param {string} [preset] a preset's key from the menu; none opens Custom Slide Size
 */
export function openSlideSizeDialog(root, apply, opener, ch, preset) {
  root.querySelector(".cfd")?.remove();
  const span = ch?.querySelector("[data-pssw]");
  const cur = [Number(span?.dataset.pssw) || 13.333, Number(span?.dataset.pssh) || 7.5];
  const chosen = PRESETS.find((p) => p[0] === preset);
  // Picking the size the deck already has changes nothing.
  if (chosen && Math.abs(chosen[2] - cur[0]) < 0.01 && Math.abs(chosen[3] - cur[1]) < 0.01) return void opener?.focus();
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", chosen ? "Slide Size" : "Custom Slide Size");
  el.dataset.testid = "slide-size-dialog";
  const opts = PRESETS.map((p) => `<option value="${p[0]}">${p[1]}</option>`).join("");
  const fields = chosen
    ? ""
    : `<label>Slides sized for<select data-k="preset" data-testid="ss-preset"><option value="">Custom</option>${opts}</select></label>
  <label>Width (in)<input type="number" min="1" max="56" step="0.01" value="${cur[0]}" data-k="w" data-testid="ss-width"></label>
  <label>Height (in)<input type="number" min="1" max="56" step="0.01" value="${cur[1]}" data-k="h" data-testid="ss-height"></label>`;
  el.innerHTML = `<div class="cfd-b">
  <h2>${chosen ? "Slide Size" : "Custom Slide Size"}</h2>${fields}
  <p>You are scaling to a new slide size. Do you want to maximize the size of your content, or scale it down to ensure it fits on the new slide?</p>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="maximize" data-testid="ss-maximize">Maximize</button><button type="button" data-a="fit" data-testid="ss-fit">Ensure Fit</button><button type="button" data-a="cancel" data-testid="ss-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const err = el.querySelector("[data-e]");
  const pick = el.querySelector('[data-k="preset"]');
  const w = el.querySelector('[data-k="w"]');
  const h = el.querySelector('[data-k="h"]');
  pick?.addEventListener("change", () => {
    const p = PRESETS.find((x) => x[0] === pick.value);
    if (p) (w.value = String(p[2])), (h.value = String(p[3]));
  });
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const go = async (scale) => {
    const args = chosen ? { size: chosen[0], scale } : { width: Number(w.value), height: Number(h.value), unit: "in", scale };
    try {
      await apply("design.slide-size=" + JSON.stringify(args));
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
  (pick || el.querySelector('[data-a="fit"]')).focus();
}
