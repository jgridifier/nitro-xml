// SPDX-License-Identifier: MIT
// PowerPoint's Paragraph dialog (Line Spacing > Line Spacing Options…, #1426): spacing before and after in points,
// line spacing as a multiple or exactly in points, and indentation before text with a first-line or hanging indent in
// inches. A blank box leaves that setting as it is. It only builds `home.paragraph=<key>:<value>;…`; the engine
// validates the values and owns the refusal text, which stays in the dialog.

const row = (label, html) => `<label>${label}${html}</label>`;
const num = (k, step, min) => `<input type="number" step="${step}"${min == null ? "" : ` min="${min}"`} data-k="${k}" data-testid="paragraph-${k}" autocomplete="off">`;

export function openParagraphDialog(root, apply, opener) {
  root.querySelector(".cfd")?.remove();
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", "Paragraph");
  el.dataset.testid = "paragraph-dialog";
  el.innerHTML = `<div class="cfd-b">
  <h2>Paragraph</h2>
  ${row("Spacing before (pt)", num("before", "1", 0))}
  ${row("Spacing after (pt)", num("after", "1", 0))}
  ${row("Line spacing", `<select data-k="line" data-testid="paragraph-line"><option value="">(unchanged)</option><option value="1">Single</option><option value="1.5">1.5 lines</option><option value="2">Double</option><option value="multiple">Multiple</option><option value="exact">Exactly</option></select>`)}
  ${row("At (lines, or points for Exactly)", num("at", "0.01", 0))}
  ${row("Indentation before text (in)", num("indent", "0.01", 0))}
  ${row("Special", `<select data-k="special" data-testid="paragraph-special"><option value="">(unchanged)</option><option value="none">(none)</option><option value="first">First line</option><option value="hanging">Hanging</option></select>`)}
  ${row("By (in)", num("by", "0.01", 0))}
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="paragraph-ok">OK</button><button type="button" data-a="cancel" data-testid="paragraph-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const v = (k) => el.querySelector(`[data-k="${k}"]`).value.trim();
  const err = el.querySelector("[data-e]");
  const close = () => {
    el.remove();
    opener?.focus();
  };
  /** The command id for what was filled in; `null` when nothing was. Inches become points (72 to the inch). */
  const build = () => {
    const parts = [];
    if (v("before")) parts.push("before:" + v("before"));
    if (v("after")) parts.push("after:" + v("after"));
    const line = v("line");
    if (line === "exact") parts.push("exact:" + v("at"));
    else if (line === "multiple") parts.push("multiple:" + v("at"));
    else if (line) parts.push("multiple:" + line);
    const pt = (inch) => String(Math.round(Number(inch) * 72 * 100) / 100);
    if (v("indent")) parts.push("indent:" + pt(v("indent")));
    const special = v("special");
    if (special === "none") parts.push("first:0");
    else if (special && v("by")) parts.push("first:" + (special === "hanging" ? "-" : "") + pt(v("by")));
    return parts.length ? "home.paragraph=" + parts.join(";") : null;
  };
  const ok = async () => {
    const id = build();
    if (!id) return close();
    try {
      await apply(id);
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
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
  el.querySelector("input").focus();
}
