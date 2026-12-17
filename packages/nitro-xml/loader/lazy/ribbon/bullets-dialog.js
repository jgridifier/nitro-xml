// SPDX-License-Identifier: MIT
// PowerPoint's Bullets and Numbering dialog (Home > Paragraph > Bullets / Numbering > Bullets and Numbering…): the
// marker, its Size as a percent of the text (25 to 400) and its Color (Automatic follows the text), and Start at for
// numbers. It only builds `home.bullets=<json>` / `home.numbering=<json>`; the engine checks the values and owns the
// refusal text, which stays in the dialog. Lazy: loaded only when the dialog opens.

const BULLETS = [
  ["filled-round", "• Filled Round"],
  ["hollow-round", "o Hollow Round"],
  ["filled-square", "▪ Filled Square"],
  ["hollow-square", "□ Hollow Square"],
  ["star", "❖ Star"],
  ["arrow", "➢ Arrow"],
  ["check", "✓ Checkmark"],
  ["dash", "– Dash"],
];
const NUMBERS = [
  ["arabicPeriod", "1. 2. 3."],
  ["arabicParenR", "1) 2) 3)"],
  ["arabicParenBoth", "(1) (2) (3)"],
  ["romanUcPeriod", "I. II. III."],
  ["romanLcPeriod", "i. ii. iii."],
  ["alphaUcPeriod", "A. B. C."],
  ["alphaLcPeriod", "a. b. c."],
  ["alphaUcParenR", "A) B) C)"],
  ["alphaLcParenR", "a) b) c)"],
];

const opts = (list) => list.map(([v, l]) => `<option value="${v}">${l}</option>`).join("");

/**
 * @param {HTMLElement} root the ribbon's root, which hosts the dialog
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement | null} opener focused again when the dialog closes
 * @param {"bullets" | "numbered"} [tab] which list opens first
 */
export function openBulletsDialog(root, apply, opener, tab = "bullets") {
  root.querySelector(".cfd")?.remove();
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", "Bullets and Numbering");
  el.dataset.testid = "bullets-dialog";
  el.innerHTML = `<div class="cfd-b">
  <h2>Bullets and Numbering</h2>
  <label>List<select data-k="kind" data-testid="bullets-kind"><option value="bullets">Bulleted</option><option value="numbered">Numbered</option></select></label>
  <label data-for="bullets">Bullet<select data-k="bullet" data-testid="bullets-style">${opts(BULLETS)}</select></label>
  <label data-for="numbered">Numbering<select data-k="number" data-testid="bullets-number">${opts(NUMBERS)}</select></label>
  <label data-for="numbered">Start at<input type="number" min="1" max="9999" step="1" value="1" data-k="start" data-testid="bullets-start" autocomplete="off"></label>
  <label>Size (% of text)<input type="number" min="25" max="400" step="5" value="100" data-k="size" data-testid="bullets-size" autocomplete="off"></label>
  <label>Color<select data-k="auto" data-testid="bullets-color-mode"><option value="keep">(unchanged)</option><option value="auto">Automatic</option><option value="pick">Pick…</option></select></label>
  <label data-for="pick">Pick a colour<input type="color" value="#000000" data-k="color" data-testid="bullets-color"></label>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="bullets-ok">OK</button><button type="button" data-a="cancel" data-testid="bullets-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const field = (k) => el.querySelector(`[data-k="${k}"]`);
  const v = (k) => field(k).value.trim();
  field("kind").value = tab === "numbered" ? "numbered" : "bullets";
  /** Show the rows the chosen list and colour mode use. */
  const sync = () => {
    for (const row of el.querySelectorAll("[data-for]")) {
      const f = row.dataset.for;
      row.hidden = f === "pick" ? v("auto") !== "pick" : f !== v("kind");
    }
  };
  sync();
  const err = el.querySelector("[data-e]");
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const build = () => {
    const numbered = v("kind") === "numbered";
    const args = { value: numbered ? v("number") : v("bullet") };
    if (numbered) args.startAt = Number(v("start"));
    if (v("size")) args.size = Number(v("size"));
    if (v("auto") === "auto") args.color = "auto";
    else if (v("auto") === "pick") args.color = v("color").replace("#", "").toUpperCase();
    return `${numbered ? "home.numbering" : "home.bullets"}=${JSON.stringify(args)}`;
  };
  const ok = async () => {
    try {
      await apply(build());
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
  el.addEventListener("change", sync);
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "ok") ok();
    else if (a === "cancel") close();
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.tagName === "INPUT") ok();
  });
  field("kind").focus();
}
