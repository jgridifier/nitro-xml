// SPDX-License-Identifier: MIT
// A refused Home command says why in a message box, as Excel does: a font size outside 1 to 409, a font name that is
// empty or too long, and Fill with nothing to copy. The engine's refusal reaches here as an error carrying one of
// these codes; the caller still raises it as a `nitro-error`. Lazy chunk: off the eager brotli budget.
import { openDialog } from "./xlsx-dialog-kit.js";

/** Codes of the Font boxes and of Fill (`FONT_FILL_REFUSAL_CODES` in the wasm handle). */
export const HOME_REFUSALS = new Set(["font_size_invalid", "font_name_invalid", "fill_nothing"]);

/** Message box for one refusal; resolves when it is dismissed. */
export function showHomeRefusal(el, err) {
  const { dlg, done } = openDialog(el, {
    testid: "home-refusal",
    title: "Microsoft Excel",
    html: `<p data-testid="home-refusal-message" role="alert"></p><div class="foot"><button type="button" class="ok" data-testid="home-refusal-ok">OK</button></div>`,
  });
  dlg.querySelector("[data-testid=home-refusal-message]").textContent = err.message;
  const ok = dlg.querySelector("[data-testid=home-refusal-ok]");
  ok.addEventListener("click", () => dlg.close());
  ok.focus();
  return done;
}
