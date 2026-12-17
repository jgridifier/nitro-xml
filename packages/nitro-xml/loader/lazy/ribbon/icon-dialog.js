// SPDX-License-Identifier: MIT
// Insert > Icons (#1434): PowerPoint's icon picker. Search, browse by group, pick one or more and Insert; each goes on
// the slide as an SVG picture with a PNG copy (pptx-picture.js), one undo step each, a little apart so they don't
// stack. A host can offer its own icons with `el.iconSet = [[group, [[name, words, svg], ...]], ...]`, where `svg` is
// a whole SVG document; they come first.
import { ICON_GROUPS, iconSvg } from "./icon-set.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {HTMLElement} el the nitro-pptx element
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {(e: unknown) => void} [fail] reports a refused insert
 */
export function openIconDialog(root, el, opener, fail) {
  root.querySelector(".cfd")?.remove();
  const own = Array.isArray(el.iconSet) ? el.iconSet : [];
  /** Every icon: {group, name, words, svg} with `svg` the document that goes on the slide. */
  const all = [
    ...own.flatMap(([g, list]) => (list || []).map(([name, words, svg]) => ({ group: g, name, words: words || "", svg }))),
    ...ICON_GROUPS.flatMap(([g, list]) => list.map(([name, words, markup]) => ({ group: g, name, words, svg: iconSvg(markup) }))),
  ];
  const box = document.createElement("div");
  box.className = "cfd";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", "Insert Icons");
  box.dataset.testid = "icon-dialog";
  box.innerHTML = `<div class="cfd-b ic-b">
  <h2>Insert Icons</h2>
  <label>Search<input type="search" data-k="q" data-testid="ic-search" placeholder="Search icons"></label>
  <div class="ic-list" data-l></div>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="ic-insert" disabled>Insert</button><button type="button" data-a="cancel" data-testid="ic-cancel">Cancel</button></div></div>`;
  root.appendChild(box);
  const list = box.querySelector("[data-l]");
  const ok = box.querySelector('[data-a="ok"]');
  const err = box.querySelector("[data-e]");
  const picked = new Set();
  const paint = (q) => {
    const words = q.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const hit = (ic) => words.every((w) => `${ic.name} ${ic.words} ${ic.group}`.toLowerCase().includes(w));
    const groups = [...new Set(all.map((ic) => ic.group))];
    list.innerHTML =
      groups
        .map((g) => {
          const items = all.map((ic, i) => [ic, i]).filter(([ic]) => ic.group === g && hit(ic));
          if (!items.length) return "";
          return `<h3>${esc(g)}</h3><div class="ic-grid">${items
            .map(
              ([ic, i]) =>
                `<button type="button" class="ic" data-i="${i}" aria-pressed="${picked.has(i)}" title="${esc(ic.name)}" aria-label="${esc(ic.name)}"><img alt="" src="data:image/svg+xml,${encodeURIComponent(ic.svg)}"></button>`,
            )
            .join("")}</div>`;
        })
        .join("") || `<p>No icons match.</p>`;
  };
  paint("");
  const close = () => {
    box.remove();
    opener?.focus();
  };
  const insert = async () => {
    ok.disabled = true;
    const mod = await import("../pptx-picture.js");
    let n = 0;
    for (const i of picked) {
      try {
        // A few icons go in a row from the slide's centre, 1.25 in apart.
        const stage = el.shadowRoot && el.shadowRoot.querySelector("[aria-roledescription=slide]");
        const at = stage ? { x: stage.offsetWidth / 2 + (n - (picked.size - 1) / 2) * 120, y: stage.offsetHeight / 2 } : undefined;
        await mod.insertSvg(el, all[i].svg, { width: 96, at });
        n++;
      } catch (e) {
        err.textContent = e && e.message ? e.message : String(e);
        fail && fail(e);
        ok.disabled = false;
        return;
      }
    }
    close();
  };
  box.querySelector('[data-k="q"]').addEventListener("input", (e) => paint(e.target.value));
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const ic = e.target.closest?.(".ic");
    if (ic) {
      const i = Number(ic.dataset.i);
      if (picked.has(i)) picked.delete(i);
      else picked.add(i);
      ic.setAttribute("aria-pressed", String(picked.has(i)));
      ok.disabled = !picked.size;
      ok.textContent = picked.size > 1 ? `Insert (${picked.size})` : "Insert";
      return;
    }
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "cancel") close();
    else if (a === "ok" && picked.size) void insert();
  });
  box.addEventListener("dblclick", (e) => {
    const ic = e.target.closest?.(".ic");
    if (!ic) return;
    picked.add(Number(ic.dataset.i));
    void insert();
  });
  box.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  });
  box.querySelector('[data-k="q"]').focus();
}
