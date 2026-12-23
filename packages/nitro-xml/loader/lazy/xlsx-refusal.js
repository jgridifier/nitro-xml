// SPDX-License-Identifier: MIT
// A refused Font box value (a size outside 1 to 409, a name that is empty or too long) or Table Design change (a name
// that is taken, a total row with merged cells in the way) says why in a message box. The engine's refusal reaches here
// as a coded error; the caller still raises it as a `nitro-error`.
// Fill with nothing to copy (`fill_nothing`) shows no box, as in Excel: it is only the coded `nitro-error`.
// Lazy chunk: off the eager brotli budget.
import { cleanMessage, openDialog } from "./xlsx-dialog-kit.js";

/** Codes that get a message box (the Font boxes' refusals in the wasm handle's `FONT_FILL_REFUSAL_CODES`). */
const FONT = new Set(["font_size_invalid", "font_name_invalid"]);

/** What the message box for this refusal is called; null for one that gets none (Resize Table shows its own). */
export function refusalTitle(command, code) {
  if (FONT.has(code)) return "Font";
  return /^table\.(?!resize)/.test(command || "") ? "Table Design" : null;
}

/** Message box for one refusal; resolves when it is dismissed. */
export function showRefusal(el, title, err) {
  const { dlg, done } = openDialog(el, {
    testid: "home-refusal",
    title,
    html: `<p data-testid="home-refusal-message" role="alert"></p><div class="foot"><button type="button" class="ok" data-testid="home-refusal-ok">OK</button></div>`,
  });
  dlg.querySelector("[data-testid=home-refusal-message]").textContent = cleanMessage(err);
  const ok = dlg.querySelector("[data-testid=home-refusal-ok]");
  ok.addEventListener("click", () => dlg.close());
  ok.focus();
  return done;
}
