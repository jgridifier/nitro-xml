// SPDX-License-Identifier: MIT
// Small one-field modals: Character Spacing > More Spacing… (a spacing in points) and Alt Text (#1424, the text a
// screen reader says), the Insert Hyperlink address (#558), More Columns, and the section name for Add Section and Rename Section (#1433). They only build the command id (`home.char-spacing=<pt>`, `format.alt-text=<text>`); the engine
// validates the value and owns the refusal text.

const KINDS = {
  spacing: { title: "Character Spacing", field: '<label>Spacing (pt)<input type="number" step="0.1" value="0" data-testid="spacing-value" autocomplete="off"></label>', id: "home.char-spacing=", blank: false },
  alt: { title: "Alt Text", field: '<label>Describe this object for someone who cannot see it<textarea rows="3" data-testid="alt-text-value"></textarea></label>', id: "format.alt-text=", blank: true, start: (c) => c?.querySelector("[data-wpalt]")?.dataset.wpalt || "" },
  // Sections (#1433): Add Section asks for the new section's name, as PowerPoint does; Rename starts from the current name.
  "section-add": { title: "Add Section", field: '<label>Section name<input type="text" maxlength="255" value="Untitled Section" data-testid="section-name" autocomplete="off"></label>', id: "home.section-add=", blank: false },
  // Insert > Link (#558): a web or mail address for the selected text (a bare `www.` address gets https://), or a slide
  // of this deck (`#next`, `#slide=3`). It starts from the link the caret or the selected shape already has (`data-plink`),
  // so Edit Link reads what is there.
  link: {
    title: "Insert Hyperlink",
    field:
      '<label>Link to<select data-testid="link-to"><option value="">Web page or email</option><option value="#first">First slide</option>' +
      '<option value="#last">Last slide</option><option value="#next">Next slide</option><option value="#previous">Previous slide</option></select></label>' +
      '<label>Address<input type="text" spellcheck="false" autocomplete="off" placeholder="https://" data-testid="link-address"></label>',
    blank: false,
    open: openLink,
    build: (el) => {
      const to = el.querySelector("select").value || el.querySelector("input").value.trim();
      return to && `insert.link=${to}`;
    },
  },
  // Home > Columns > More Columns…: how many columns and the space between them, in inches (sent in points).
  columns: {
    title: "Columns",
    field: '<label>Number<input type="number" min="1" max="16" step="1" value="2" data-testid="columns-number" autocomplete="off"></label><label>Spacing (in)<input type="number" min="0" step="0.01" value="0" data-testid="columns-spacing" autocomplete="off"></label>',
    blank: false,
    build: (el) => {
      const [n, gap] = [...el.querySelectorAll("input")].map((i) => i.value.trim());
      const pt = Math.round(Number(gap || 0) * 72 * 100) / 100;
      return n ? `home.columns=${JSON.stringify({ value: n, spacing: pt })}` : "";
    },
  },
  section: { title: "Rename Section", field: '<label>Section name<input type="text" maxlength="255" data-testid="section-name" autocomplete="off"></label>', id: "home.section-rename=", blank: false, start: sectionName },
};

/** Fill the link dialog: the current link, and the deck's slides by number and title once the engine has listed them. */
function openLink(el, chrome) {
  const [to, address] = [el.querySelector("select"), el.querySelector("input")];
  const now = linkAddress(chrome);
  const show = () => (address.parentElement.hidden = !!to.value);
  const pick = (v) => {
    to.value = v;
    show();
  };
  to.addEventListener("change", show);
  if (now.startsWith("#")) pick(now);
  else address.value = now;
  const d = chrome && chrome.getRootNode().host?._d;
  if (!d) return;
  const was = to.value;
  d._request("sa", () => d._worker.postMessage({ type: "sa", op: "pptx-slide-titles", arg: "" })).then((msg) => {
    JSON.parse(msg.result).titles.forEach((title, i) => to.append(new Option(`${i + 1}. ${title || "Slide " + (i + 1)}`, `#slide=${i + 1}`)));
    if (now.startsWith("#") && to.value === was) pick(now); // the slide is in the list now
  }, () => {}); // without the list the other choices still work
}

/** The link the caret or the selected shape already has, from the chrome's `data-plink` (blank when none). */
export function linkAddress(chrome) {
  return (chrome && chrome.querySelector("[data-plink]")?.dataset.plink) || "";
}

/** The current slide's section name from the chrome (`data-psections` lists `[name, first, count]`, `data-psec` the index). */
function sectionName(chrome) {
  const strip = chrome && chrome.querySelector("[data-psections]");
  try {
    const runs = strip ? JSON.parse(strip.dataset.psections) : [];
    return (runs[Number(strip.dataset.psec)] || [""])[0];
  } catch {
    return "";
  }
}

/**
 * Open the dialog over `root`. `apply(id)` runs the command (a promise); focus returns to `opener` on close.
 * A refusal from the engine stays in the dialog as text and the form remains open.
 */
export function openSpacingDialog(root, apply, opener, kind = "spacing", chrome = null) {
  const k = KINDS[kind] || KINDS.spacing;
  root.querySelector(".cfd")?.remove();
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", k.title);
  el.dataset.testid = kind === "alt" ? "alt-text-dialog" : kind === "link" ? "link-dialog" : kind === "columns" ? "columns-dialog" : kind.startsWith("section") ? "section-dialog" : "spacing-dialog";
  el.innerHTML = `<div class="cfd-b">
  <h2>${k.title}</h2>
  ${k.field}
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="spacing-ok">OK</button><button type="button" data-a="cancel" data-testid="spacing-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const input = el.querySelector("input,textarea");
  if (k.open) k.open(el, chrome);
  else if (k.start) input.value = k.start(chrome);
  const err = el.querySelector("[data-e]");
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const ok = async () => {
    const v = k.build ? k.build(el) : input.value.trim();
    if (!v && !k.blank) return;
    try {
      const r = await apply(k.build ? v : k.id + v);
      if (r && r.pe) throw new Error(r.pe.message);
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
    } else if (e.key === "Enter" && !e.shiftKey && e.target.tagName !== "BUTTON") {
      e.preventDefault();
      ok();
    }
  });
  (input.parentElement.hidden ? el.querySelector("select") : input).focus();
  input.select();
}
