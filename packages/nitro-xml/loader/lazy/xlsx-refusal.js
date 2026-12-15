// SPDX-License-Identifier: MIT
// A refused Font box value says why in a message box (a size outside 1 to 409, a name that is empty or too long). The
// engine's refusal reaches here as an error carrying one of these codes; the caller still raises it as a `nitro-error`.
// Fill with nothing to copy (`fill_nothing`) shows no box, as in Excel: it is only the coded `nitro-error`.
// Lazy chunk: off the eager brotli budget.
import { openDialog } from "./xlsx-dialog-kit.js";

/** Codes that get a message box (the Font boxes' refusals in the wasm handle's `FONT_FILL_REFUSAL_CODES`). */
export const HOME_REFUSALS = new Set(["font_size_invalid", "font_name_invalid"]);

/** Message box for one refusal; resolves when it is dismissed. */
export function showHomeRefusal(el, err) {
  const { dlg, done } = openDialog(el, {
    testid: "home-refusal",
    title: "Font",
    html: `<p data-testid="home-refusal-message" role="alert"></p><div class="foot"><button type="button" class="ok" data-testid="home-refusal-ok">OK</button></div>`,
  });
  dlg.querySelector("[data-testid=home-refusal-message]").textContent = err.message;
  const ok = dlg.querySelector("[data-testid=home-refusal-ok]");
  ok.addEventListener("click", () => dlg.close());
  ok.focus();
  return done;
}
