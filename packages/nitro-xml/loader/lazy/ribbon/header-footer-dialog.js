// SPDX-License-Identifier: MIT
// PowerPoint's Header and Footer dialog (Insert > Header & Footer, #1428): date and time (updating, or fixed text),
// slide number, footer text and "Don't show on title slide", applied to this slide or to all slides. It opens filled
// in from what the current slide shows (the chrome's data-phf* attributes) and only builds
// `insert.header-footer=<json>`; the engine owns the placeholders and the refusal text, which stays in the dialog.

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {Element} [ch] the chrome element whose data-phf* attributes describe the current slide
 */
export function openHeaderFooterDialog(root, apply, opener, ch) {
  root.querySelector(".cfd")?.remove();
  const st = (k) => ch?.querySelector(`[data-${k}]`)?.dataset[k] ?? "";
  const date = st("phfd");
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", "Header and Footer");
  el.dataset.testid = "header-footer-dialog";
  const box = (k, label, on) => `<label><input type="checkbox" data-k="${k}" data-testid="hf-${k}"${on ? " checked" : ""}> ${label}</label>`;
  const radio = (v, label) => `<label><input type="radio" name="hf-date" value="${v}" data-testid="hf-date-${v}"${(date || "auto") === v ? " checked" : ""}> ${label}</label>`;
  el.innerHTML = `<div class="cfd-b">
  <h2>Header and Footer</h2>
  ${box("date", "Date and time", !!date)}
  ${radio("auto", "Update automatically")}
  ${radio("fixed", "Fixed")}
  <label>Fixed date<input type="text" data-k="dateText" data-testid="hf-dateText" autocomplete="off" value="${esc(st("phfdt"))}"></label>
  ${box("number", "Slide number", st("phfn") === "1")}
  ${box("footer", "Footer", st("phff") === "1")}
  <label>Footer text<input type="text" data-k="footerText" data-testid="hf-footerText" autocomplete="off" value="${esc(st("phfft"))}"></label>
  ${box("title", "Don't show on title slide", false)}
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="slide" data-testid="hf-apply">Apply</button><button type="button" data-a="all" data-testid="hf-apply-all">Apply to All</button><button type="button" data-a="cancel" data-testid="hf-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const q = (k) => el.querySelector(`[data-k="${k}"]`);
  const err = el.querySelector("[data-e]");
  const close = () => {
    el.remove();
    opener?.focus();
  };
  /** The command id for the dialog's state, applied to this slide or to every slide. */
  const build = (applyTo) => {
    const args = { applyTo, slideNumber: q("number").checked, notOnTitle: q("title").checked };
    const fixed = el.querySelector('input[name="hf-date"]:checked')?.value === "fixed";
    args.date = !q("date").checked ? "off" : fixed ? "fixed" : "auto";
    if (fixed) args.dateText = q("dateText").value;
    args.footer = q("footer").checked ? q("footerText").value : false;
    return "insert.header-footer=" + JSON.stringify(args);
  };
  const go = async (applyTo) => {
    try {
      await apply(build(applyTo));
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "slide" || a === "all") go(a);
    else if (a === "cancel") close();
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.type === "text") go("slide");
  });
  q("date").focus();
}
