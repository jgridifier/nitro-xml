// SPDX-License-Identifier: MIT
// Insert > Equation (#1441): Office's equation editor in a dialog. You type the equation the way Office takes it
// (x=(-b±√(b^2-4ac))/2a, \alpha, ∑_(k=0)^n▒k) and the preview builds it up as you type; the Symbols and Structures
// rows put a character or a template at the caret, and the gallery starts from one of PowerPoint's built-in
// equations. Insert adds it to the slide (in Word, at the caret); with an equation selected the dialog opens on it and Update changes it, one
// undo step either way. The worker builds the preview (`math-preview`) and reads the selection (`equation-info`: in
// PowerPoint the selected equation, in Word the one beside the caret); the
// engine checks the equation and owns the refusal text, which stays in the dialog.

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/** The Symbols row: what the Equation tab's Symbols gallery shows first. */
export const EQ_SYMBOLS = "±∓×÷⋅∞≠≈≡≤≥≪≫∝∼→←⇒⇔∀∃∈∉⊂⊆∪∩∅∂∇√∑∏∫∮′°αβγδεθλμπρστφχψωΓΔΘΛΠΣΦΨΩ⋯";

/**
 * The Structures row: [name, template, caret offset from the template's start]. The caret lands in the first box
 * to fill, as Office puts it in a new structure's first placeholder.
 */
export const EQ_STRUCTURES = [
  ["Fraction", "()/()", 1],
  ["Superscript", "^()", 2],
  ["Subscript", "_()", 2],
  ["Radical", "√()", 2],
  ["Root with degree", "√(&)", 2],
  ["Integral", "∫_()^()▒", 3],
  ["Summation", "∑_()^()▒", 3],
  ["Brackets", "()", 1],
  ["Matrix (2×2)", "■(&@&)", 2],
  ["Function", "sin⁡", 4],
  ["Limit", "lim┬()⁡", 5],
  ["Accent (hat)", "\u0302", 1],
  ["Overbar", "\u0305", 1],
  ["Plain text", '""', 1],
];

/** `text` with `insert` put in place of the selection [start, end), and where the caret goes after it. */
export function insertAt(text, start, end, insert, caret = insert.length) {
  const s = Math.max(0, Math.min(start, text.length));
  const e = Math.max(s, Math.min(end, text.length));
  return { text: text.slice(0, s) + insert + text.slice(e), caret: s + Math.min(caret, insert.length) };
}

/** The command an Insert or Update sends. */
export function equationCommand(linear, update) {
  return `${update ? "equation.edit" : "insert.equation"}=${JSON.stringify({ linear: String(linear).trim() })}`;
}

async function sa(el, op, arg) {
  const d = el && el._d;
  if (!d) return null;
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op, arg: arg || "" }));
  return msg.result;
}

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {HTMLElement} el the nitro-pptx element
 */
export async function openEquationDialog(root, apply, opener, el) {
  root.querySelector(".cfd")?.remove();
  const d = el && el._d;
  d && d._events && d._events.flushNow && d._events.flushNow();
  let info = { selected: null, builtin: [] };
  try {
    info = JSON.parse((await sa(el, "equation-info", "")) || "{}");
  } catch {
    // An engine without the op: the dialog still inserts typed equations.
    info = { selected: null, builtin: [] };
  }
  const update = !!(info.selected && info.selected.linear);
  const box = document.createElement("div");
  box.className = "cfd";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", update ? "Edit Equation" : "Equation");
  box.dataset.testid = "equation-dialog";
  const builtin = Array.isArray(info.builtin) ? info.builtin : [];
  box.innerHTML = `<div class="cfd-b eq-b">
  <h2>${update ? "Edit Equation" : "Equation"}</h2>
  ${builtin.length ? `<label>Start from<select data-k="gal" data-testid="eq-gallery"><option value="">Blank equation</option>${builtin.map((b, i) => `<option value="${i}">${esc(b.name)}</option>`).join("")}</select></label>` : ""}
  <label>Type the equation<textarea data-k="lin" data-testid="eq-linear" rows="2" spellcheck="false" autocomplete="off" placeholder="x=(-b±√(b^2-4ac))/2a"></textarea></label>
  <div class="eq-prev" data-p data-testid="eq-preview" aria-live="polite"></div>
  <h3>Symbols</h3>
  <div class="eq-row" data-testid="eq-symbols">${[...EQ_SYMBOLS].map((c) => `<button type="button" class="ic sym" data-s="${esc(c)}" title="${esc(c)}" aria-label="${esc(c)}">${esc(c)}</button>`).join("")}</div>
  <h3>Structures</h3>
  <div class="eq-row" data-testid="eq-structures">${EQ_STRUCTURES.map(([n], i) => `<button type="button" class="eq-st" data-t="${i}" title="${esc(n)}">${esc(n)}</button>`).join("")}</div>
  <p class="eq-tip">Type \\alpha, \\sum or \\pm for a symbol; ^ and _ for scripts; a/b for a fraction.</p>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="eq-insert">${update ? "Update" : "Insert"}</button><button type="button" data-a="cancel" data-testid="eq-close">Close</button></div></div>`;
  root.appendChild(box);
  const lin = box.querySelector('[data-k="lin"]');
  const prev = box.querySelector("[data-p]");
  const err = box.querySelector("[data-e]");
  const ok = box.querySelector('[data-a="ok"]');
  const gal = box.querySelector('[data-k="gal"]');
  if (update) lin.value = info.selected.linear;
  let seq = 0;
  let timer = 0;
  const preview = () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const mine = ++seq;
      const text = lin.value;
      ok.disabled = !text.trim();
      if (!text.trim()) return void (prev.innerHTML = "");
      try {
        const mathml = await sa(el, "math-preview", text);
        // A later keystroke's preview wins.
        if (mine === seq && typeof mathml === "string") prev.innerHTML = mathml;
      } catch (e) {
        if (mine === seq) prev.textContent = text;
      }
    }, 40);
  };
  const put = (insert, caret) => {
    const r = insertAt(lin.value, lin.selectionStart ?? lin.value.length, lin.selectionEnd ?? lin.value.length, insert, caret);
    lin.value = r.text;
    lin.focus();
    lin.setSelectionRange(r.caret, r.caret);
    preview();
  };
  const close = () => {
    clearTimeout(timer);
    box.remove();
    opener?.focus();
  };
  const submit = async () => {
    const text = lin.value.trim();
    if (!text) return;
    ok.disabled = true;
    err.textContent = "";
    try {
      await apply(equationCommand(text, update));
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      ok.disabled = false;
      return;
    }
    close();
  };
  lin.addEventListener("input", preview);
  gal?.addEventListener("change", () => {
    const b = builtin[Number(gal.value)];
    if (gal.value !== "" && b) {
      lin.value = b.linear;
      preview();
    }
  });
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const s = e.target.closest?.("[data-s]");
    if (s) return put(s.dataset.s);
    const t = e.target.closest?.("[data-t]");
    if (t) {
      const [, tpl, at] = EQ_STRUCTURES[Number(t.dataset.t)] || [];
      return tpl && put(tpl, at);
    }
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "cancel") close();
    else if (a === "ok") void submit();
  });
  box.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && !e.shiftKey && e.target === lin) {
      e.preventDefault();
      void submit();
    }
  });
  ok.disabled = !lin.value.trim();
  preview();
  lin.focus();
  lin.setSelectionRange(lin.value.length, lin.value.length);
}
