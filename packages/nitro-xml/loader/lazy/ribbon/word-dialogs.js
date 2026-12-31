// SPDX-License-Identifier: MIT
// Word's small ribbon dialogs: Link, Header, Footer, Drop Cap, Custom Margins, More Paper Sizes, Watermark, Footnote,
// Endnote and Caption. Each is a list of
// fields and a function that turns their values into one command id; the engine checks the values and its refusal is shown
// in the dialog, which stays open.

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");

/** What the engine says the controls show for the caret (`data-<key>` as JSON), or `{}`. */
const state = (ch, key) => {
  const text = ch?.querySelector(`[data-${key}]`)?.dataset[key];
  return text ? JSON.parse(text) : {};
};
/** An engine refusal in words for the user: without the step it rolled back and its code, and as a sentence. */
export const reason = (e) => {
  const text = String((e && e.message) || e).replace(/^rolled back `[^`]*`: /, "").replace(/^[a-z][a-z0-9_]*: /, "");
  return text.charAt(0).toUpperCase() + text.slice(1) + (/[.!?]$/.test(text) ? "" : ".");
};
const inches = (twips) => String(Math.round((twips / 1440) * 100) / 100);
const number = (k, l, v) => ({ k, l, v, type: "number", step: "0.05", min: "0" });

const TOKENS = [
  ["{page}", "Page number"],
  ["{pages}", "Number of pages"],
  ["{date}", "Date"],
];
const headerFooter = (part, title) => (ch) => {
  const all = state(ch, "whf");
  const now = all[part] || {};
  return {
    title,
    note: now.more ? `This ${part} holds more than one line of text (a picture, a table or more lines). Applying replaces it.` : "",
    fields: [
      { k: "left", l: "Left", v: now.left },
      { k: "center", l: "Center", v: now.center },
      { k: "right", l: "Right", v: now.right },
      { k: "differentFirst", l: "Different first page", v: all.differentFirst, type: "checkbox" },
    ],
    tokens: TOKENS,
    remove: now.left || now.center || now.right || now.more ? `insert.${part}={}` : "",
    build: (v) => {
      const same = !!v.differentFirst === !!all.differentFirst;
      if (same) delete v.differentFirst;
      return `insert.${part}=${JSON.stringify(v)}`;
    },
  };
};

const note = (kind, name) => (ch) => {
  const now = state(ch, "wnote");
  const here = now.kind === kind;
  return {
    title: here ? `Edit ${name}` : `Insert ${name}`,
    fields: [{ k: "text", l: `${name} text`, v: here ? now.text : "", type: "textarea", required: true }],
    build: (v) => `references.${kind}=${v.text.trim()}`,
  };
};

const DIALOGS = {
  footnote: note("footnote", "Footnote"),
  endnote: note("endnote", "Endnote"),
  caption: () => ({
    title: "Caption",
    fields: [
      { k: "label", l: "Label", v: "Figure", options: [["Figure", "Figure"], ["Table", "Table"], ["Equation", "Equation"]] },
      { k: "text", l: "Text after the number", v: "" },
    ],
    build: (v) => "references.caption=" + JSON.stringify(v),
  }),
  watermark: (ch) => {
    const now = ch?.querySelector("[data-wmark]")?.dataset.wmark;
    return {
      title: "Custom Watermark",
      fields: [
        { k: "text", l: "Text", v: now && now !== "none" ? now : "", required: true },
        { k: "color", l: "Color", v: "silver", options: [["silver", "Silver"], ["gray", "Gray"], ["red", "Red"], ["blue", "Blue"], ["black", "Black"]] },
        { k: "diagonal", l: "Diagonal", v: true, type: "checkbox" },
        { k: "faint", l: "Semitransparent", v: true, type: "checkbox" },
      ],
      build: (v) => "design.watermark=" + JSON.stringify(v),
    };
  },
  link: (ch, el) => {
    const now = state(ch, "wlink");
    const picked = el._nxSel && el._nxSel.text;
    return {
      title: now.href ? "Edit Link" : "Link",
      fields: [
        { k: "href", l: "Address (a web page or an email address)", v: now.href, required: true },
        ...(picked || now.href ? [] : [{ k: "text", l: "Text to show", v: "" }]),
      ],
      remove: now.href ? 'insert.link={"remove":true}' : "",
      build: (v) => {
        let href = v.href.trim();
        // As Word reads what is typed: an email address, or a web page without its https://.
        if (/^[^\s:/@]+@[^\s/@]+\.[^\s/@]+$/.test(href)) href = "mailto:" + href;
        else if (!/^[a-z][a-z0-9+.-]*:/i.test(href)) href = "https://" + href;
        return "insert.link=" + JSON.stringify({ href, text: v.text || "" });
      },
    };
  },
  header: headerFooter("header", "Header"),
  footer: headerFooter("footer", "Footer"),
  dropcap: (ch) => {
    const now = state(ch, "wcap");
    const kind = ch?.querySelector("[data-pcap]")?.dataset.pcap;
    return {
      title: "Drop Cap",
      fields: [
        { k: "kind", l: "Position", v: !kind || kind === "none" ? "drop" : kind, options: [["none", "None"], ["drop", "Dropped"], ["margin", "In Margin"]] },
        { ...number("lines", "Lines to drop", String(now.lines || 3)), step: "1", min: "1" },
        { ...number("distance", "Distance from text (pt)", String(now.distance || 0)), step: "1" },
      ],
      build: (v) => "insert.drop-cap=" + JSON.stringify({ kind: v.kind, lines: Number(v.lines) || 0, distance: Number(v.distance) || 0 }),
    };
  },
  margins: (ch) => {
    const [t, r, b, l] = state(ch, "wsect").sides || [1440, 1440, 1440, 1440];
    return {
      title: "Custom Margins",
      fields: [number("t", "Top (in)", inches(t)), number("b", "Bottom (in)", inches(b)), number("l", "Left (in)", inches(l)), number("r", "Right (in)", inches(r))],
      build: (v) => `layout.margins=${v.t || 0},${v.r || 0},${v.b || 0},${v.l || 0}`,
    };
  },
  paper: (ch) => {
    const [w, h] = state(ch, "wsect").paper || [12240, 15840];
    return {
      title: "Paper Size",
      fields: [number("w", "Width (in)", inches(w)), number("h", "Height (in)", inches(h))],
      build: (v) => `layout.size=${v.w || 0},${v.h || 0}`,
    };
  },
};

/** A message box for a press that was refused: its command's name and the reason, until OK, Enter or Escape. */
export function showRefusal(root, title, e, opener) {
  root.querySelector(".cfd")?.remove();
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "alertdialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", title);
  el.dataset.testid = "word-refusal";
  el.innerHTML = `<div class="cfd-b"><h2>${esc(title)}</h2><p role="alert" style="margin:0">${esc(reason(e))}</p><div class="cfd-a"><button type="button" class="ok" data-testid="word-refusal-ok">OK</button></div></div>`;
  const close = () => {
    el.remove();
    opener.focus();
  };
  el.addEventListener("click", (x) => {
    x.stopPropagation();
    if (x.target.closest("button")) close();
  });
  el.addEventListener("keydown", (x) => {
    x.stopPropagation();
    if (x.key !== "Escape") return;
    x.preventDefault();
    close();
  });
  root.appendChild(el);
  el.querySelector("button").focus();
}

/**
 * @param {string} kind a key of DIALOGS
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {{focus: () => void}} opener gets focus back when the dialog closes
 * @param {Element | null} ch the chrome element that holds the engine's state
 * @param {any} host the viewer element
 */
export function openWordDialog(kind, root, apply, opener, ch, host) {
  root.querySelector(".cfd")?.remove();
  const d = DIALOGS[kind](ch, host);
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", d.title);
  el.dataset.testid = `word-${kind}-dialog`;
  /** What every kind of field carries. */
  const named = (f) => `data-k="${f.k}" data-testid="word-${kind}-${f.k}"`;
  const field = (f) =>
    f.options
      ? `<label>${f.l}<select ${named(f)}>${f.options.map(([v, l]) => `<option value="${v}"${v === f.v ? " selected" : ""}>${l}</option>`).join("")}</select></label>`
      : f.type === "textarea"
      ? `<label>${f.l}<textarea rows="3" ${named(f)}>${esc(f.v ?? "")}</textarea></label>`
      : f.type === "checkbox"
      ? `<label class="cfd-chk"><input type="checkbox" ${named(f)}${f.v ? " checked" : ""}> ${f.l}</label>`
      : `<label>${f.l}<input type="${f.type || "text"}"${f.step ? ` step="${f.step}" min="${f.min}"` : ""} ${named(f)} autocomplete="off" value="${esc(f.v ?? "")}"></label>`;
  el.innerHTML = `<div class="cfd-b">
  <h2>${d.title}</h2>
  ${d.note ? `<p class="cfd-h">${d.note}</p>` : ""}
  ${d.fields.map(field).join("")}
  ${d.tokens ? `<div class="cfd-t">${d.tokens.map(([t, l]) => `<button type="button" data-token="${t}">${l}</button>`).join("")}</div>` : ""}
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a">${d.remove ? `<button type="button" data-a="remove" data-testid="word-${kind}-remove">Remove</button>` : ""}<button type="button" data-a="ok" data-testid="word-${kind}-ok">OK</button><button type="button" data-a="cancel" data-testid="word-${kind}-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const inputs = [...el.querySelectorAll("[data-k]")];
  const err = el.querySelector("[data-e]");
  let last = inputs[0];
  const close = () => {
    el.remove();
    opener.focus();
  };
  const run = async (id) => {
    try {
      const r = await apply(id);
      if (r && r.pe) throw r.pe;
    } catch (e) {
      err.textContent = reason(e);
      return;
    }
    close();
  };
  const ok = () => {
    const empty = d.fields.find((f, i) => f.required && !inputs[i].value.trim());
    if (empty) return void (err.textContent = `${empty.l}: fill this in first.`);
    return run(d.build(Object.fromEntries(inputs.map((i) => [i.dataset.k, i.type === "checkbox" ? i.checked : i.value]))));
  };
  el.addEventListener("focusin", (e) => {
    if (e.target.dataset.k && e.target.type === "text") last = e.target;
  });
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const b = e.target.closest?.("button");
    if (!b) return;
    if (b.dataset.token) {
      last.setRangeText(b.dataset.token, last.selectionStart, last.selectionEnd, "end");
      last.focus();
    } else if (b.dataset.a === "ok") ok();
    else if (b.dataset.a === "remove") run(d.remove);
    else if (b.dataset.a === "cancel") close();
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.localName === "input") {
      e.preventDefault();
      ok();
    }
  });
  inputs[0].focus();
  inputs[0].select?.();
}
