// SPDX-License-Identifier: MIT
// Word-style caret speech for the editing surface (lazy). The caret is drawn, not a native text caret, so
// assistive tech cannot follow it: after a navigation key the live region says what Word with NVDA/JAWS
// says. Left/Right read the character at the caret, Ctrl+Left/Right the word, everything else (Up, Down,
// Home, End, Page keys, a click) the line, and a selection reads its text followed by "selected".
import { announce } from "./sr-live.js";

/** Keys after which the caret is spoken. */
export const NAV_KEYS = new Set(["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]);

/** A long selection is cut so one Select All does not read the document aloud. */
const MAX_SELECTION_CHARS = 200;

function spokenChar(ch) {
  if (ch === undefined) return "blank";
  if (ch === " " || ch === " ") return "space";
  if (ch === "\t") return "tab";
  return ch;
}

/**
 * What to say. `move` is the key that moved the caret ({ key, ctrl, alt }); `at` the caret's line text and
 * its offset in code points; `selected` the selected text ("" when the selection is collapsed).
 */
export function caretSpeech(move, at, selected) {
  if (selected) {
    const cut = selected.length > MAX_SELECTION_CHARS ? selected.slice(0, MAX_SELECTION_CHARS) + "…" : selected;
    return `${cut} selected`;
  }
  const cps = Array.from(at.line);
  const sideways = move.key === "ArrowLeft" || move.key === "ArrowRight";
  if (sideways && (move.ctrl || move.alt)) {
    const word = /^\s*(\S+)/.exec(cps.slice(at.offset).join(""));
    return word ? word[1] : "blank";
  }
  if (sideways) return spokenChar(cps[at.offset]);
  return at.line.trim() ? at.line : "blank";
}

/** Speak the caret after a navigation key. */
export function announceCaret(el, move, at, selected) {
  announce(el, caretSpeech(move, at, selected));
}
