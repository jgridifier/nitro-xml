// SPDX-License-Identifier: MIT
// The name under a large ribbon button, on two lines as Office draws it: "Text to / Columns", and a menu's arrow at the
// end of the second line ("Conditional / Formatting v") or alone on it ("Table / v"). Every large button is then the same
// height, its arrow sits in the same place, and a tab takes less room.

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/** `label` cut at the space that makes its longer line shortest; `[label]` when it is one word. */
export function twoLines(label) {
  const words = String(label).split(" ").filter(Boolean);
  let best = null;
  for (let i = 1; i < words.length; i++) {
    const lines = [words.slice(0, i).join(" "), words.slice(i).join(" ")];
    const width = Math.max(lines[0].length, lines[1].length);
    if (!best || width < best.width) best = { lines, width };
  }
  return best ? best.lines : [words.join(" ")];
}

/** Markup of the name: `arrow` is the menu arrow's svg markup, or "". Its text content is the label itself. */
export function bigLabel(label, arrow = "") {
  const [a, b] = twoLines(label);
  const first = `<span class="lt">${esc(a)}</span>`;
  if (!b) return `<span class="ll">${first}${arrow ? `<span>${arrow}</span>` : ""}</span>`;
  return `<span class="ll">${first} <span><span class="lt">${esc(b)}</span>${arrow}</span></span>`;
}

/** Give the button another name (Protect Sheet becomes Unprotect Sheet), keeping its two lines and its arrow. */
export function setFace(button, text) {
  const face = button.querySelector("span");
  if (!face || face.textContent === text) return false;
  if (!face.classList.contains("ll")) face.textContent = text;
  else face.outerHTML = bigLabel(text, face.querySelector("svg")?.outerHTML || "");
  return true;
}
