// SPDX-License-Identifier: MIT
// PowerPoint's and Word's AutoCorrect as you type: what is on (the engine makes the corrections, nitro_xml_pptx::autocorrect)
// and the AutoCorrect Options dialog (Review > AutoCorrect Options). On by default, as in Office; `autocorrect="off"` on the
// element turns it off. The choices are the browser's, not the file's: they are kept in localStorage. Lazy.

/** Each option, with the name Office gives it; `docx`: only Word has it here. */
export const OPTIONS = [
  ["sentences", "Capitalize first letter of sentences"],
  ["initials", "Correct TWo INitial CApitals"],
  ["days", "Capitalize names of days"],
  ["replace", "Replace common typing slips and (c), (tm)"],
  ["quotes", "Straight quotes with “smart quotes”"],
  ["symbols", "Fractions (1/2) with ½, hyphens (--) with a dash"],
  ["lists", "Automatic bulleted and numbered lists"],
  ["links", "Web and email addresses with links", "docx"],
  ["ordinals", "Ordinals (1st) with superscript", "docx"],
  ["borders", "Three hyphens (---) and Enter with a line", "docx"],
];
/** The engine op that takes the options, by app. */
const op = (el) => (el.localName === "nitro-docx" ? "docx-autocorrect" : "pptx-autocorrect");
const KEY = "nitro-xml:autocorrect";

/** The options saved in this browser; what is not saved is on. */
export function saved(store = globalThis.localStorage) {
  let data = null;
  try {
    data = JSON.parse(store.getItem(KEY));
  } catch {
    data = null; // no storage here, or not ours: everything on
  }
  return Object.fromEntries(OPTIONS.map(([k]) => [k, !(data && data[k] === false)]));
}

/** What the engine is told: the options, or "" when the element turns AutoCorrect off. */
export function engineOptions(el, options = saved()) {
  if ((el.getAttribute("autocorrect") || "").toLowerCase() === "off") return "";
  const from = el.closest && el.closest("[lang]");
  const lang = (from && from.getAttribute("lang")) || (globalThis.navigator && navigator.language) || "en";
  return JSON.stringify({ ...options, english: /^en\b/i.test(lang) });
}

/** Tell the engine of the open document what to correct, now and when the attribute changes. `action` is the shell's own path. */
export function applyAutocorrect(el, action) {
  if (!el._nxAutocorrect && typeof MutationObserver === "function" && el.isConnected) {
    el._nxAutocorrect = new MutationObserver(() => {
      if (el.document) action(op(el), engineOptions(el)).catch((e) => el._emitError(e));
    });
    el._nxAutocorrect.observe(el, { attributes: true, attributeFilter: ["autocorrect"] });
  }
  return action(op(el), engineOptions(el));
}

/** Review > AutoCorrect Options. */
export function openAutocorrectDialog(root, el, opener) {
  root.querySelector(".cfd")?.remove();
  const off = engineOptions(el) === "";
  const now = saved();
  const word = el.localName === "nitro-docx";
  const box = document.createElement("div");
  box.className = "cfd";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", "AutoCorrect Options");
  box.dataset.testid = "autocorrect-dialog";
  box.innerHTML = `<div class="cfd-b"><h2>AutoCorrect Options</h2>
  <p style="margin:0">As you type:</p>
  ${OPTIONS.filter((o) => word || !o[2]).map(([k, label]) => `<label style="display:flex;gap:8px;align-items:center"><input type="checkbox" data-k="${k}" data-testid="autocorrect-${k}"${now[k] ? " checked" : ""}${off ? " disabled" : ""}> ${label}</label>`).join("")}
  <p style="margin:0">${off ? "AutoCorrect is turned off for this editor." : "Ctrl+Z right after a correction takes it back and keeps what you typed."}</p>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="autocorrect-ok">OK</button><button type="button" data-a="cancel" data-testid="autocorrect-cancel">Cancel</button></div></div>`;
  root.append(box);
  const close = () => {
    box.remove();
    opener?.focus();
  };
  const ok = async () => {
    if (off) return close();
    // What this app does not show keeps its setting.
    const next = { ...now, ...Object.fromEntries([...box.querySelectorAll("[data-k]")].map((c) => [c.dataset.k, c.checked])) };
    try {
      await el.shellAction(op(el), engineOptions(el, next));
    } catch (e) {
      box.querySelector("[data-e]").textContent = String((e && e.message) || e);
      return;
    }
    try {
      localStorage.setItem(KEY, JSON.stringify(next));
    } catch (e) {
      // It holds for this document; say that it will not be remembered.
      box.querySelector("[data-e]").textContent = "This browser does not let the page save settings, so they last until the file is closed.";
      console.warn("nitro-xml: AutoCorrect options not saved", e);
      return;
    }
    close();
  };
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "ok") void ok();
    else if (a === "cancel") close();
  });
  box.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.tagName !== "BUTTON") {
      e.preventDefault();
      void ok();
    }
  });
  (box.querySelector("input:not(:disabled)") || box.querySelector("button")).focus();
}
