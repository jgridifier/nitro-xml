// SPDX-License-Identifier: MIT
// PowerPoint's colour pickers (#1172): Font Color, Shape Fill and Shape Outline are split buttons. The face applies the
// last-used colour; the arrow opens the menu: the deck's theme colours (10 across, a base row and five tint or shade
// rows), Standard Colors, No Fill / No Outline, More Colors, and for the outline Weight and Dashes.
// Every choice is a command id `<command>=<value>` (`home.shape-fill=scheme:accent1:60000:40000`, `home.font-color=C00000`,
// `home.shape-fill=none`); the engine owns the colour and refuses a bad value. The deck's theme colours arrive on the
// pptx strip as `data-ptheme` (ten `RRGGBB`, Background 1 to Accent 6). A theme colour is sent as a scheme reference so
// it is saved as `a:schemeClr` with lumMod/lumOff; the swatch shown here uses the same luminance math the painter does.
// The menu itself is format-agnostic (#1193): `o.spec` says which commands the pickers run, how a theme cell is written
// and how a stored choice shows as a swatch. pptx is the default spec below; Excel's is color-spec-xlsx.js.

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");

/** Grid columns, left to right, with the names PowerPoint speaks. */
export const THEME_SLOTS = [
  ["bg1", "Background 1"],
  ["tx1", "Text 1"],
  ["bg2", "Background 2"],
  ["tx2", "Text 2"],
  ["accent1", "Accent 1"],
  ["accent2", "Accent 2"],
  ["accent3", "Accent 3"],
  ["accent4", "Accent 4"],
  ["accent5", "Accent 5"],
  ["accent6", "Accent 6"],
];
const ACCENT_STEPS = [[20, 80], [40, 60], [60, 40], [75], [50]];
/** The five rows under the base row, as `[lumMod %, lumOff %]`: PowerPoint's own steps per column. */
const STEPS = {
  bg1: [[95], [85], [75], [65], [50]],
  tx1: [[50, 50], [65, 35], [75, 25], [85, 15], [95, 5]],
  bg2: [[90], [75], [50], [25], [10]],
  tx2: [[10, 90], [25, 75], [50, 50], [75], [50]],
};
/** PowerPoint's Standard Colors. */
export const STANDARD = [
  ["C00000", "Dark Red"],
  ["FF0000", "Red"],
  ["FFC000", "Orange"],
  ["FFFF00", "Yellow"],
  ["92D050", "Light Green"],
  ["00B050", "Green"],
  ["00B0F0", "Light Blue"],
  ["0070C0", "Blue"],
  ["002060", "Dark Blue"],
  ["7030A0", "Purple"],
];
/** Text Highlight Color's fixed palette: the colours a highlighter comes in (no theme colours, no More Colors). */
export const HIGHLIGHTS = [
  ["FFFF00", "Yellow"],
  ["00FF00", "Bright Green"],
  ["00FFFF", "Turquoise"],
  ["FF00FF", "Pink"],
  ["0000FF", "Blue"],
  ["FF0000", "Red"],
  ["000080", "Dark Blue"],
  ["008080", "Teal"],
  ["008000", "Green"],
  ["800080", "Violet"],
  ["800000", "Dark Red"],
  ["808000", "Dark Yellow"],
  ["808080", "Gray-50%"],
  ["C0C0C0", "Gray-25%"],
  ["000000", "Black"],
];
/** Where a picker starts: PowerPoint's Font Color is red, shapes start from the theme's Accent 1, the highlighter is yellow, table Shading starts from Accent 1 like Shape Fill. */
const DEFAULT_LAST = { font: "C00000", fill: "scheme:accent1", outline: "scheme:accent1", highlight: "FFFF00", shading: "scheme:accent1", textOutline: "scheme:tx1", shadow: "000000" };

const NAMES = [
  ["Black", "000000"], ["Dark Gray", "404040"], ["Gray", "808080"], ["Light Gray", "BFBFBF"], ["White", "FFFFFF"],
  ["Dark Red", "C00000"], ["Red", "FF0000"], ["Brick Red", "C0504D"], ["Rose", "E6B8B7"], ["Pink", "FF99CC"], ["Brown", "7F3F00"],
  ["Orange", "F79646"], ["Gold", "FFC000"], ["Yellow", "FFFF00"], ["Tan", "EEECE1"], ["Cream", "FDEADA"],
  ["Lime", "92D050"], ["Olive Green", "9BBB59"], ["Green", "00B050"], ["Dark Green", "006100"],
  ["Aqua", "4BACC6"], ["Teal", "008080"], ["Turquoise", "00B0F0"], ["Sky Blue", "9DC3E6"],
  ["Blue", "4F81BD"], ["Dark Blue", "1F497D"], ["Navy", "002060"], ["Blue-Gray", "44546A"], ["Indigo", "3F3F76"],
  ["Purple", "8064A2"], ["Violet", "7030A0"], ["Lavender", "CCC1DA"],
];
const rgb = (hex) => [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16));
/** The name PowerPoint would give a colour: the nearest of a short list (Office names its swatches from its own list). */
export function colorName(hex) {
  const [r, g, b] = rgb(hex);
  let best = "Gray";
  let bd = Infinity;
  for (const [n, h] of NAMES) {
    const [r2, g2, b2] = rgb(h);
    const d = 2 * (r - r2) ** 2 + 4 * (g - g2) ** 2 + 3 * (b - b2) ** 2;
    if (d < bd) [best, bd] = [n, d];
  }
  return best;
}

/** `lumMod` / `lumOff` (percent) applied to a colour's HSL lightness, the way the painter resolves them. */
export function tint(hex, mod, off = 0) {
  const [r, g, b] = rgb(hex).map((v) => v / 255);
  const mx = Math.max(r, g, b);
  const mn = Math.min(r, g, b);
  const l = (mx + mn) / 2;
  const d = mx - mn;
  const s = d === 0 ? 0 : d / (1 - Math.abs(2 * l - 1));
  let h = 0;
  if (d !== 0) h = (mx === r ? ((g - b) / d + 6) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4) / 6;
  const l2 = Math.min(1, Math.max(0, (l * mod) / 100 + off / 100));
  const c = (1 - Math.abs(2 * l2 - 1)) * s;
  const f = (n) => {
    const k = (n + h * 12) % 12;
    return l2 - (c / 2) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
  };
  return [f(0), f(8), f(4)].map((v) => Math.round(v * 255).toString(16).padStart(2, "0")).join("").toUpperCase();
}

/** The grid: 6 rows of `{ value, hex, name }` per theme column, given the ten base colours. */
export function themeGrid(base) {
  const rows = Array.from({ length: 6 }, () => []);
  THEME_SLOTS.forEach(([slot, label], col) => {
    const hex = base[col];
    const name = colorName(hex);
    rows[0].push({ value: `scheme:${slot}`, hex, name: `${name}, ${label}` });
    (STEPS[slot] || ACCENT_STEPS).forEach(([mod, off], i) => {
      const how = off ? `Lighter ${off}%` : `Darker ${100 - mod}%`;
      rows[i + 1].push({ value: `scheme:${slot}:${mod * 1000}${off ? ":" + off * 1000 : ""}`, hex: tint(hex, mod, off || 0), name: `${name}, ${label}, ${how}` });
    });
  });
  return rows;
}

/** The colour a stored choice shows as: a scheme reference through the theme, a hex as it is. */
export function swatchHex(value, base) {
  if (!value || value === "none") return null;
  if (!value.startsWith("scheme:")) return value.replace(/^#/, "").toUpperCase();
  const [, name, mod, off] = value.split(":");
  const col = THEME_SLOTS.findIndex(([slot]) => slot === name);
  if (col < 0 || !base[col]) return null;
  return mod ? tint(base[col], Number(mod) / 1000, Number(off || 0) / 1000) : base[col];
}

/** The flyouts a picker kind offers, each `[grp, label, testid]`; one shows only when the button has items of that grp. */
const SUBMENUS = {
  outline: [["weight", "Weight", "color-weight"], ["dash", "Dashes", "color-dashes"], ["arrows", "Arrows", "color-arrows"]],
  fill: [["gradient", "Gradient", "color-gradient"], ["transparency", "Transparency", "color-transparency"]],
  textOutline: [["weight", "Weight", "color-text-weight"]],
};
const DASH_ARRAYS = { solid: "", sysDot: "2 2", sysDash: "4 2", dash: "8 3", dashDot: "8 3 2 3", lgDash: "12 3", lgDashDot: "12 3 2 3", lgDashDotDot: "12 3 2 3 2 3" };
const preview = (w, dash) =>
  `<svg class="cpm-ln" viewBox="0 0 40 8" aria-hidden="true"><path d="M1 4h38" stroke="currentColor" stroke-width="${w}" fill="none"${dash ? ` stroke-dasharray="${dash}"` : ""}/></svg>`;

const KIND = {
  font: { cmd: "home.font-color", label: "Font Color" },
  fill: { cmd: "home.shape-fill", label: "Shape Fill", none: ["No Fill", "color-no-fill"] },
  outline: { cmd: "home.shape-outline", label: "Shape Outline", none: ["No Outline", "color-no-outline"] },
  highlight: { cmd: "home.highlight", label: "Text Highlight Color", none: ["No Highlight", "color-no-highlight"], palette: HIGHLIGHTS },
  shading: { cmd: "tabledesign.shading", label: "Shading", none: ["No Fill", "color-no-shading"] },
  // The Format Shape pane's shadow colour: the pane says which command a pick makes (`it.make`).
  shadow: { cmd: "format.shadow", label: "Shadow Color" },
  // Shape Format > WordArt Styles > Text Outline (#1434): the outline round the letters, not the shape's.
  textOutline: { cmd: "format.text-outline", label: "Text Outline", none: ["No Outline", "color-no-text-outline"] },
};

/**
 * What a format brings to the menu. `kinds[k]`: the command a pick runs, the menu's name and the entry that clears it
 * (`[label, test id, value]`, value defaulting to `none`); `last`: where each picker starts; `grid(base)`: the theme grid
 * as rows of `{ value, hex, name }`; `swatch(value, base)`: the colour a stored choice shows as.
 */
export const PPTX_SPEC = { kinds: KIND, last: DEFAULT_LAST, grid: themeGrid, swatch: swatchHex };

/**
 * @param {{ root: HTMLElement, act: (op: string, arg?: string) => Promise<unknown>, ch: () => Element | null,
 *   byKey: Map<string, any>, testId: (x: any) => string, refocus: () => void, fail: (e: unknown) => void, sync: () => void,
 *   spec?: typeof PPTX_SPEC }} o
 */
export function attachColorPickers(o) {
  const { kinds: KIND, last: start, grid: gridOf, swatch } = o.spec || PPTX_SPEC;
  const last = { ...start };
  // Recent Colors live for the life of this ribbon (one per element): never written anywhere, so nothing can fail to save.
  const RECENT_MAX = 10;
  const recent = [];
  const remember = (hex) => {
    const at = recent.indexOf(hex);
    if (at >= 0) recent.splice(at, 1);
    recent.unshift(hex);
    recent.length = Math.min(recent.length, RECENT_MAX);
  };
  const pop = document.createElement("div");
  // `dm` gives it the dropdown look and keeps keys and presses in it away from the document; `cpm` is this menu.
  pop.className = "dm cpm";
  pop.setAttribute("role", "menu");
  pop.hidden = true;
  pop.dataset.testid = "color-menu";
  o.root.append(pop);
  let opener = null;
  let kind = null;
  // A button outside the ribbon (the Format Shape pane) may say which command a pick makes, and takes the focus back.
  let make = null;
  let back = null;
  const refocus = () => (back && back.isConnected ? back.focus() : o.refocus());
  const theme = () => {
    const el = o.ch() && o.ch().querySelector("[data-ptheme]");
    const base = el && el.dataset.ptheme ? el.dataset.ptheme.split(",") : [];
    return base.length === THEME_SLOTS.length && base.every((h) => /^[0-9A-Fa-f]{6}$/.test(h)) ? base.map((h) => h.toUpperCase()) : null;
  };
  const split = (btn) => btn.closest(".cps") || btn;

  const run = (cmd, value) =>
    Promise.resolve(o.act("cmd", make ? make(value) : `${cmd}=${value}`)).then(
      () => o.sync(),
      (e) => {
        o.fail(e);
        throw e;
      },
    );
  const apply = (k, value, remember = true) =>
    run(KIND[k].cmd, value).then(
      () => {
        if (remember && value !== "none" && value !== "auto") last[k] = value;
        paint();
      },
      () => {},
    );

  // ---- the menu ----
  const sw = (c, tid) =>
    `<button type="button" role="menuitem" class="sw" tabindex="-1" data-v="${esc(c.value)}" data-testid="${esc(tid || "color-swatch-" + c.value.replace(/[^A-Za-z0-9]+/g, "-"))}" aria-label="${esc(c.name)}" title="${esc(c.name)}" style="--c:#${c.hex}"></button>`;
  const item = (label, tid, extra = "") => `<button type="button" role="menuitem" class="it" tabindex="-1" data-testid="${tid}" ${extra}><span>${esc(label)}</span></button>`;
  function render(k, it) {
    // A line-style list (Excel's Borders > Line Style): previews of the lines, no palette.
    if (KIND[k].lines) {
      pop.innerHTML = KIND[k].lines
        .map(([v, label, w, dash, dbl]) => {
          const path = dbl ? `<path d="M1 2.5h38M1 5.5h38" stroke="currentColor" stroke-width="1" fill="none"/>` : `<path d="M1 4h38" stroke="currentColor" stroke-width="${w}" fill="none"${dash ? ` stroke-dasharray="${dash}"` : ""}/>`;
          return `<button type="button" role="menuitem" class="it" tabindex="-1" data-testid="line-style-${esc(v)}" data-c="${esc(KIND[k].cmd)}=${esc(v)}"><svg class="cpm-ln" viewBox="0 0 40 8" aria-hidden="true">${path}</svg><span>${esc(label)}</span></button>`;
        })
        .join("");
      pop.setAttribute("aria-label", KIND[k].label);
      return;
    }
    // A fixed palette (Text Highlight Color): rows of five swatches, then the entry that clears it. No theme, no More Colors.
    if (KIND[k].palette) {
      const chips = KIND[k].palette.map(([hex, name]) => ({ value: hex, hex, name }));
      let h = `<div class="cpm-h">${esc(KIND[k].label)}</div><div class="cpm-g" role="group" aria-label="${esc(KIND[k].label)}">`;
      for (let at = 0; at < chips.length; at += 5) h += `<div class="cpm-r" data-row="h${at / 5}">${chips.slice(at, at + 5).map((c) => sw(c)).join("")}</div>`;
      h += "</div>";
      h += item(KIND[k].none[0], KIND[k].none[1], 'data-v="none"');
      pop.innerHTML = h;
      pop.setAttribute("aria-label", KIND[k].label);
      return;
    }
    const base = theme();
    const grid = base ? gridOf(base) : null;
    const std = STANDARD.map(([hex, name]) => ({ value: hex, hex, name }));
    let h = "";
    if (grid) h += `<div class="cpm-h">Theme Colors</div><div class="cpm-g" role="group" aria-label="Theme Colors">${grid.map((r, i) => `<div class="cpm-r" data-row="t${i}">${r.map((c) => sw(c)).join("")}</div>`).join("")}</div>`;
    h += `<div class="cpm-h">Standard Colors</div><div class="cpm-g" role="group" aria-label="Standard Colors"><div class="cpm-r" data-row="s">${std.map((c) => sw(c)).join("")}</div></div>`;
    // Excel's Recent Colors: the custom colours picked in More Colors, newest first, shared by every picker.
    if (recent.length) h += `<div class="cpm-h">Recent Colors</div><div class="cpm-g" role="group" aria-label="Recent Colors"><div class="cpm-r" data-row="r">${recent.map((hex) => sw({ value: hex, hex, name: "#" + hex }, "color-recent-" + hex)).join("")}</div></div>`;
    const none = KIND[k].none;
    if (none) h += item(none[0], none[1], `data-v="${none[2] || "none"}"`);
    h += item("More Colors…", "color-more", 'data-more="1"');
    // Plain entries under the swatches (Shape Fill > Picture…): each sends its own command.
    for (const m of (it.m || []).filter((m) => m.grp === "direct")) h += `<button type="button" role="menuitem" class="it" tabindex="-1" data-testid="${esc(o.testId(m))}" data-c="${esc(m.c)}"><span>${esc(m.l)}</span></button>`;
    // The flyouts under the swatches: Shape Outline's Weight, Dashes and Arrows, Shape Fill's Gradient and Transparency.
    const subs = SUBMENUS[k] ? SUBMENUS[k].filter(([grp]) => (it.m || []).some((m) => m.grp === grp)) : [];
    if (subs.length) {
      for (const [grp, label, tid] of subs) {
        h += `<button type="button" role="menuitem" class="it sub" tabindex="-1" data-testid="${tid}" data-sub="${grp}" aria-haspopup="menu" aria-expanded="false"><span>${label}</span><i aria-hidden="true">▸</i></button>`;
        h += `<div class="dm cpm-fly" role="menu" aria-label="${label}" data-fly="${grp}" hidden>${it.m
          .filter((m) => m.grp === grp)
          .map((m) => `<button type="button" role="menuitem" class="it" tabindex="-1" data-testid="${esc(o.testId(m))}" data-c="${esc(m.c)}">${grp === "weight" ? preview(Number(m.c.split(":")[1]) * 1.333, "") : grp === "dash" ? preview(2, DASH_ARRAYS[m.dash]) : ""}<span>${esc(m.l)}</span></button>`)
          .join("")}</div>`;
      }
    }
    pop.innerHTML = h;
    pop.setAttribute("aria-label", KIND[k].label);
  }
  /** Rows of focusable controls, for the arrow keys: the swatch rows, then one control per row. */
  const rows = () => {
    const out = [];
    for (const r of pop.querySelectorAll(":scope > .cpm-g > .cpm-r")) out.push([...r.querySelectorAll("button")]);
    for (const b of pop.querySelectorAll(":scope > button.it")) out.push([b]);
    return out;
  };
  const fly = () => pop.querySelector(".cpm-fly:not([hidden])");
  function closeFly(focus) {
    const f = fly();
    if (!f) return;
    const parent = pop.querySelector(`[data-sub="${f.dataset.fly}"]`);
    f.hidden = true;
    parent.setAttribute("aria-expanded", "false");
    focus && parent.focus();
  }
  function openFly(parent) {
    closeFly(false);
    const f = pop.querySelector(`[data-fly="${parent.dataset.sub}"]`);
    f.hidden = false;
    parent.setAttribute("aria-expanded", "true");
    f.style.top = parent.offsetTop + "px";
    const flip = pop.getBoundingClientRect().right + f.offsetWidth > innerWidth;
    f.style.left = flip ? "auto" : "100%";
    f.style.right = flip ? "100%" : "auto";
    f.querySelector("button").focus();
  }
  function close(focus) {
    if (!opener) return;
    const b = opener;
    opener = null;
    kind = null;
    pop.hidden = true;
    b.setAttribute("aria-expanded", "false");
    focus && refocus();
  }
  function open(arrow, it) {
    if (opener === arrow) return close(true);
    close(false);
    kind = it.pick;
    opener = arrow;
    make = it.make || null;
    back = it.back || null;
    render(kind, it);
    const r = split(arrow).getBoundingClientRect();
    const b = o.root.getBoundingClientRect();
    pop.hidden = false;
    pop.style.left = Math.max(0, Math.min(r.left - b.left, b.width - pop.offsetWidth)) + "px";
    // Low in a pane the menu moves up to stay whole.
    pop.style.top = (back ? Math.max(0, Math.min(r.bottom - b.top, b.height - pop.offsetHeight)) : r.bottom - b.top) + "px";
    arrow.setAttribute("aria-expanded", "true");
    (pop.querySelector("button.sw") || pop.querySelector("button")).focus();
  }

  // ---- More Colors ----
  function openMore(k) {
    close(false);
    o.root.querySelector(".cfd.cpd")?.remove();
    const el = document.createElement("div");
    el.className = "cfd cpd";
    el.setAttribute("role", "dialog");
    el.setAttribute("aria-modal", "true");
    el.setAttribute("aria-label", "More Colors");
    el.dataset.testid = "color-more-dialog";
    el.innerHTML = `<div class="cfd-b"><h2>More Colors</h2>
      <label>Hex <input data-f="hex" data-testid="color-more-hex" autocomplete="off" spellcheck="false" placeholder="RRGGBB" aria-describedby="cpd-e"></label>
      <i class="cpd-prev" data-prev aria-hidden="true"></i>
      <p id="cpd-e" class="cfd-e" role="alert" data-testid="color-more-error" data-e></p>
      <div class="cfd-a"><button type="button" data-a="ok" data-testid="color-more-ok">OK</button><button type="button" data-a="cancel" data-testid="color-more-cancel">Cancel</button></div></div>`;
    o.root.append(el);
    const input = el.querySelector("input");
    const done = () => {
      el.remove();
      refocus();
    };
    const ok = () => {
      const text = input.value.trim();
      // The engine decides what a colour is; a refusal stays here with its reason, and the host hears of it too.
      run(KIND[k].cmd, text).then(
        () => {
          last[k] = text.replace(/^#/, "").toUpperCase();
          remember(last[k]);
          paint();
          done();
        },
        (e) => {
          el.querySelector("[data-e]").textContent = String((e && e.message) || e);
          input.focus();
        },
      );
    };
    input.addEventListener("input", () => {
      el.querySelector("[data-e]").textContent = "";
      const m = /^#?([0-9a-f]{6})$/i.exec(input.value.trim());
      el.querySelector("[data-prev]").style.background = m ? "#" + m[1] : "transparent";
    });
    el.addEventListener("click", (e) => {
      e.stopPropagation();
      const a = e.target.closest?.("[data-a]")?.dataset.a;
      if (a === "ok") ok();
      else if (a === "cancel") {
        el.remove();
        refocus();
      }
    });
    el.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Tab") {
        const all = [...el.querySelectorAll("button,input")];
        const at = all.indexOf(e.target);
        all[e.shiftKey ? (at <= 0 ? all.length - 1 : at - 1) : at === all.length - 1 ? 0 : at + 1].focus();
        e.preventDefault();
      } else if (e.key === "Escape") {
        e.preventDefault();
        el.remove();
        refocus();
      } else if (e.key === "Enter" && e.target.tagName !== "BUTTON") ok();
    });
    input.focus();
  }

  // ---- events ----
  pop.addEventListener("click", (e) => {
    const t = e.target.closest("button");
    if (!t || t.disabled) return;
    // The root's own menu handling must not also act on a press in this menu.
    e.stopPropagation();
    if (t.dataset.sub) return openFly(t);
    const k = kind;
    if (t.dataset.more) return openMore(k);
    const value = t.dataset.v;
    const cmd = t.dataset.c;
    close(false);
    if (cmd) {
      // A weight or dash: the id carries its argument already.
      Promise.resolve(o.act("cmd", cmd)).then(() => o.sync(), o.fail);
    } else if (value) apply(k, value);
    refocus();
  });
  pop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    const t = e.target.closest("button");
    if (!t) return;
    const f = fly();
    if (f && f.contains(t)) {
      const l = [...f.querySelectorAll("button")];
      const i = l.indexOf(t);
      if (e.key === "ArrowDown" || e.key === "ArrowUp") l[(i + (e.key === "ArrowDown" ? 1 : -1) + l.length) % l.length].focus();
      else if (e.key === "Home") l[0].focus();
      else if (e.key === "End") l[l.length - 1].focus();
      else if (e.key === "ArrowLeft" || e.key === "Escape") closeFly(true);
      else if (e.key === "Tab") return close(false);
      else return;
      return e.preventDefault();
    }
    if (e.key === "Escape") {
      e.preventDefault();
      return close(true);
    }
    if (e.key === "Tab") return close(false);
    const grid = rows();
    const ri = grid.findIndex((r) => r.includes(t));
    const ci = grid[ri].indexOf(t);
    let to = null;
    if (e.key === "ArrowRight" && t.dataset.sub) return openFly(t), e.preventDefault();
    if (e.key === "ArrowRight") to = grid[ri][Math.min(ci + 1, grid[ri].length - 1)];
    else if (e.key === "ArrowLeft") to = grid[ri][Math.max(ci - 1, 0)];
    else if (e.key === "ArrowDown") to = grid[(ri + 1) % grid.length][Math.min(ci, grid[(ri + 1) % grid.length].length - 1)];
    else if (e.key === "ArrowUp") to = grid[(ri - 1 + grid.length) % grid.length][Math.min(ci, grid[(ri - 1 + grid.length) % grid.length].length - 1)];
    else if (e.key === "Home") to = grid[ri][0];
    else if (e.key === "End") to = grid[ri][grid[ri].length - 1];
    if (!to) return;
    e.preventDefault();
    to.focus();
  });
  const onPointer = (e) => opener && !e.composedPath().some((n) => n === pop || n === opener) && close(false);
  document.addEventListener("pointerdown", onPointer);

  /** The swatch under each face button: the last-used colour as it shows in the open deck. */
  function paint() {
    const base = theme() || [];
    for (const b of o.root.querySelectorAll('[data-sp="main"]')) {
      const hex = swatch(last[b.dataset.pick], base);
      b.style.setProperty("--cp", hex ? "#" + hex : "transparent");
    }
  }
  return {
    /** A press on a split button (`it.sp`): the face applies the last-used colour, the arrow opens the menu. */
    press(btn, it, e) {
      if (it.sp === "arrow") return open(btn, it);
      close(false);
      make = back = null;
      apply(it.pick, last[it.pick]);
      e && e.detail > 0 && o.refocus();
    },
    close: () => close(false),
    sync: paint,
    last: () => ({ ...last }),
    destroy() {
      document.removeEventListener("pointerdown", onPointer);
      pop.remove();
    },
  };
}
