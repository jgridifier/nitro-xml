// SPDX-License-Identifier: MIT
// Insert > Symbol (#1434): Office's Symbol dialog. Pick a character from a subset (or type its Unicode code) and Insert
// puts it at the caret, replacing any selected text, as one paste (one undo step). Like Office, the dialog stays open
// after Insert so a few symbols go in one after another, and the ones used come first next time ("Recently used").
// A host can add its own subset with `el.symbolSet = [[name, "characters"], ...]`; it comes first.

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/** The subsets Office lists most for slides and documents, as [name, characters]. */
export const SYMBOL_SUBSETS = [
  ["Common", "©®™§¶•·…–—°±×÷‰†‡№℅"],
  ["Punctuation", "‘’“”‚„‹›«»¿¡‽′″"],
  ["Currency", "€£¥¢$₹₽₩₪₺₫₦₱₴฿₿"],
  ["Arrows", "←↑→↓↔↕↖↗↘↙⇐⇑⇒⇓⇔↩↪↻↺➔➜"],
  ["Math", "≤≥≠≈≡∞√∛∑∏∫∂∆∇∈∉∩∪⊂⊃∧∨¬∀∃∅∝∠⊥∴∵"],
  ["Greek", "αβγδεζηθικλμνξοπρστυφχψωΓΔΘΛΞΠΣΦΨΩ"],
  ["Fractions and numbers", "½⅓⅔¼¾⅕⅛⅜⅝⅞⁰¹²³⁴⁵⁶⁷⁸⁹₀₁₂₃①②③④⑤⑥⑦⑧⑨⑩"],
  ["Shapes and marks", "✓✔✗✘★☆●○◉■□▪▫▲△►▶▼▽◄◆◇♦♥♠♣☐☑☒"],
  ["Letters", "ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÑÒÓÔÕÖØÙÚÛÜÝßàáâãäåæçèéêëìíîïñòóôõöøùúûüýÿœŒ"],
];

/** Characters used this page view, newest first (Office keeps a "Recently used symbols" row). */
const recent = [];

/** A Unicode code typed as `00A9`, `U+00A9`, `0x00A9` or `a9`, as its character; null when it is not one. */
export function charOfCode(text) {
  const hex = String(text || "")
    .trim()
    .replace(/^(u\+|0x)/i, "");
  if (!/^[0-9a-f]{1,6}$/i.test(hex)) return null;
  const n = parseInt(hex, 16);
  // No control characters, surrogate halves or code points past Unicode's end.
  if (n < 0x20 || (n >= 0x7f && n < 0xa0) || (n >= 0xd800 && n <= 0xdfff) || n > 0x10ffff) return null;
  return String.fromCodePoint(n);
}

/** `U+00A9` for a character. */
const codeOf = (ch) => `U+${ch.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}`;

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {HTMLElement} el the document element; its `_nxpPaste(text)` puts the text at the caret
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {(e: unknown) => void} [fail] reports a refused insert
 */
export function openSymbolDialog(root, el, opener, fail) {
  root.querySelector(".cfd")?.remove();
  const own = Array.isArray(el.symbolSet) ? el.symbolSet.filter((s) => Array.isArray(s) && typeof s[1] === "string") : [];
  const subsets = [...own, ...SYMBOL_SUBSETS];
  const box = document.createElement("div");
  box.className = "cfd";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", "Symbol");
  box.dataset.testid = "symbol-dialog";
  box.innerHTML = `<div class="cfd-b ic-b">
  <h2>Symbol</h2>
  <label>Subset<select data-k="set" data-testid="sym-subset">${subsets.map(([n], i) => `<option value="${i}">${esc(n)}</option>`).join("")}</select></label>
  <div class="ic-list" data-l></div>
  <label>Character code<input data-k="code" data-testid="sym-code" placeholder="00A9" autocomplete="off" spellcheck="false"></label>
  <p data-n aria-live="polite"></p>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="sym-insert" disabled>Insert</button><button type="button" data-a="cancel" data-testid="sym-close">Close</button></div></div>`;
  root.appendChild(box);
  const list = box.querySelector("[data-l]");
  const ok = box.querySelector('[data-a="ok"]');
  const err = box.querySelector("[data-e]");
  const note = box.querySelector("[data-n]");
  const code = box.querySelector('[data-k="code"]');
  const subset = box.querySelector('[data-k="set"]');
  let picked = "";
  const grid = (chars) =>
    `<div class="ic-grid">${[...chars]
      .map((ch) => `<button type="button" class="ic sym" data-c="${esc(ch)}" aria-pressed="${ch === picked}" title="${codeOf(ch)}" aria-label="${esc(ch)} ${codeOf(ch)}">${esc(ch)}</button>`)
      .join("")}</div>`;
  const paint = () => {
    const [, chars] = subsets[Number(subset.value)] || subsets[0];
    list.innerHTML = (recent.length ? `<h3>Recently used</h3>${grid(recent.join(""))}` : "") + `<h3>${esc(subset.selectedOptions[0]?.textContent || "")}</h3>${grid(chars)}`;
  };
  const pick = (ch) => {
    picked = ch || "";
    ok.disabled = !picked;
    note.textContent = picked ? `${picked} ${codeOf(picked)}` : "";
    for (const b of list.querySelectorAll(".sym")) b.setAttribute("aria-pressed", String(b.dataset.c === picked));
  };
  paint();
  const close = () => {
    box.remove();
    opener?.focus();
  };
  const insert = async () => {
    if (!picked) return;
    const paste = el._nxpPaste;
    if (typeof paste !== "function") {
      err.textContent = "Put the caret in some text first.";
      return;
    }
    ok.disabled = true;
    err.textContent = "";
    try {
      await paste(picked);
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      fail && fail(e);
      ok.disabled = false;
      return;
    }
    const i = recent.indexOf(picked);
    if (i >= 0) recent.splice(i, 1);
    recent.unshift(picked);
    recent.length = Math.min(recent.length, 20);
    ok.disabled = false;
    paint();
    pick(picked);
  };
  subset.addEventListener("change", () => paint());
  code.addEventListener("input", () => {
    const ch = charOfCode(code.value);
    err.textContent = code.value.trim() && !ch ? "Type a Unicode code, such as 00A9." : "";
    pick(ch);
  });
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const s = e.target.closest?.(".sym");
    if (s) {
      code.value = codeOf(s.dataset.c).slice(2);
      err.textContent = "";
      return pick(s.dataset.c);
    }
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "cancel") close();
    else if (a === "ok") void insert();
  });
  box.addEventListener("dblclick", (e) => {
    const s = e.target.closest?.(".sym");
    if (!s) return;
    pick(s.dataset.c);
    void insert();
  });
  box.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target === code && picked) {
      e.preventDefault();
      void insert();
    }
  });
  subset.focus();
}
