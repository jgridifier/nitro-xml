// SPDX-License-Identifier: MIT
// PowerPoint's Format Shape pane (Shape Format or Picture Format > Format Pane, or Format Shape on the right-click
// menu): the exact size, position, fill, line, shadow, text box and picture settings of the selected shapes. The boxes
// show what the engine reports (`pptx-format`), blank where the shapes differ. Enter or leaving a box applies it, Escape
// puts the value back, the arrow keys step it. Every change is one engine command on all the selected shapes, so one undo
// step. Lazy; never on the eager budget.
import { FILL_GRADIENTS, OUTLINE_DASHES, SHADOW_PRESETS } from "./ribbon/commands.js";

/** What the engine reports for the selected shapes (`crate::editor::format_view`): `{ schema: 1, count, kind, x, ... }`. */
export async function readFormat(el) {
  const d = el._d;
  if (!d) return { schema: 1, count: 0, kind: "none" };
  d._events && d._events.flushNow && d._events.flushNow();
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "pptx-format", arg: "" }));
  return JSON.parse(msg.result);
}

/** A number as a box shows it: at most two decimals, with its unit. */
export const shown = (v, unit = "") => (v == null || Number.isNaN(Number(v)) ? "" : `${Math.round(Number(v) * 100) / 100}${unit}`);

/** The number typed into a percent, point or degree box, or null when it is not one. A decimal comma is a point. */
export function typedNumber(text) {
  const m = /^\s*(-?(?:\d+(?:[.,]\d*)?|[.,]\d+))\s*(?:%|pt|°|deg)?\s*$/i.exec(String(text).replace("\u2212", "-"));
  return m ? Number(m[1].replace(",", ".")) : null;
}

/** Why the engine refused a value, without its code and the command's id (`size_invalid: format.width: ...`). */
export const reason = (e) =>
  String((e && e.message) || e)
    .replace(/^[a-z]+(_[a-z]+)+: /, "")
    .replace(/^[a-z]+\.[a-z-]+: /, "");

const LENGTH = /^(\s*-?\s*[\d.,]+)\s*(.*)$/;
/** A length typed in the pane moved by one step, in the unit it is typed in (inches when it names none). */
export function stepped(text, by) {
  const m = LENGTH.exec(String(text).replace("\u2212", "-"));
  const n = m ? Number(m[1].replace(/\s/g, "").replace(",", ".")) : 0;
  if (Number.isNaN(n)) return text;
  return `${Math.round((n + by) * 100) / 100}${m ? (m[2] === '"' ? '"' : m[2] ? " " + m[2] : "") : ""}`;
}

/** The whole shadow with one thing changed: the command starts from a preset, so what is not sent would go back to it. */
export function shadowCommand(now, change) {
  const args = { type: now && now.type === "inner" ? "inner" : "outer" };
  for (const k of ["blur", "distance", "angle", "size", "transparency"]) if (now && now[k] != null) args[k] = now[k];
  if (!("color" in change || "scheme" in change)) {
    if (now && now.scheme) Object.assign(args, now.scheme);
    else if (now && now.color) args.color = now.color;
  }
  return `format.shadow=${JSON.stringify({ ...args, ...change })}`;
}

/** A colour menu's value (`C00000`, `scheme:accent1:60000:40000`) as command arguments. */
export function colorArgs(value) {
  if (!value.startsWith("scheme:")) return { color: value.replace(/^#/, "") };
  const [, scheme, mod, off] = value.split(":");
  return { scheme, ...(mod ? { lumMod: Number(mod) } : {}), ...(off ? { lumOff: Number(off) } : {}) };
}

const TITLES = { picture: "Format Picture", line: "Format Line", table: "Format Table", chart: "Format Chart", group: "Format Group", shape: "Format Shape" };
const picks = (items) => items.map((x) => [x.c.slice(x.c.indexOf("=") + 1), x.l]);

const CSS = `.sel-pane.fmt-pane{width:280px}
.fp-body{flex:1;min-height:0;overflow-y:auto;padding-bottom:12px}
.fp-sec{border-bottom:1px solid var(--bd)}
.fp-sec[hidden],.fp-r[hidden]{display:none}
.fp-sec>summary{cursor:pointer;padding:8px 12px;font-weight:600;font-size:var(--t-sm)}
.fp-sec>summary:focus-visible{outline:2px solid var(--acc);outline-offset:-2px}
.fp-in{display:grid;gap:6px;padding:0 12px 12px}
.fp-r{display:grid;grid-template-columns:minmax(0,1fr) 116px;align-items:center;gap:8px;font-size:var(--t-sm)}
.fp-r.fp-w{grid-template-columns:minmax(0,1fr)}
.fp-r.fp-c{grid-template-columns:auto minmax(0,1fr);justify-content:start}
.fp-r input[type=text],.fp-r select,.fp-r textarea{box-sizing:border-box;width:100%;min-height:26px;padding:3px 6px;font:inherit;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);color:inherit}
.fp-r textarea{resize:vertical}
.fp-r :disabled{opacity:.5}
.fp-r input[type=range]{width:100%;margin:0;accent-color:var(--acc)}
.fp-sl{display:grid;grid-template-columns:minmax(0,1fr) 52px;gap:6px;align-items:center}
.fp-sl input[type=text]{padding:3px 4px}
.fp-col{display:inline-flex;align-items:center;justify-content:space-between;gap:6px;min-height:26px;padding:3px 8px;font:inherit;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);color:inherit;cursor:pointer}
.fp-col i{width:44px;height:14px;border:1px solid var(--bd);border-radius:2px;background:var(--c,transparent)}
.fp-err{margin:0;padding:8px 12px;color:var(--err,#b3261e);font-size:var(--t-sm)}
.fp-err:empty{display:none}`;

/**
 * Mount the pane into an <aside>. `send(op, arg)` is the ribbon's action path (so the slide and the chrome stay in step),
 * `pickColor(button, kind, make)` opens the ribbon's colour menu under a button of the pane (a pick sends `make(value)`,
 * or the menu's own command), `leave()` gives the document the keyboard back.
 */
export function mountFormatPane({ pane, el, root, send, pickColor, leave, signal }) {
  const doc = pane.ownerDocument;
  const mk = (tag, cls, text) => {
    const n = doc.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  };
  pane.replaceChildren(mk("style", "", CSS));
  const head = mk("div", "sp-head");
  const title = mk("strong", "", "Format Shape");
  const x = mk("button", "cm-x", "×");
  x.type = "button";
  x.setAttribute("aria-label", "Close the Format Shape pane");
  head.append(title, mk("span", "sp-gap"), x);
  const error = mk("p", "fp-err");
  error.setAttribute("role", "alert");
  error.dataset.testid = "format-pane-error";
  const none = mk("p", "cm-empty", "Select a shape, picture or text box to format it.");
  const body = mk("div", "fp-body");
  pane.append(head, error, none, body);

  let view = { count: 0, kind: "none" };
  let lastSig = "";
  let seq = 0;
  let from = "corner";
  /** Every control, as `paint(view)`: the pane is built once and only its values change, so focus stays put. */
  const paints = [];

  const show = (open) => {
    if (pane.hidden === !open) return;
    pane.hidden = !open;
    root && root.dispatchEvent(new CustomEvent("nitro-format-pane", { detail: { open } }));
    if (!open) leave && leave();
  };
  x.addEventListener("click", () => show(false));

  /**
   * Commands go one after another, each on what the one before left. With none under way a command starts at once, not a
   * turn later: a press on the slide may be about to select something else.
   */
  let queue = null;
  const run = (command) => {
    const one = async () => {
      error.textContent = "";
      try {
        const r = await send("cmd", typeof command === "function" ? command() : command);
        if (r && r.pe) throw new Error(r.pe.message);
      } catch (e) {
        // The engine refused it: say why here, where it was typed, and show what the shapes still have.
        error.textContent = reason(e);
      }
      await refresh(true);
    };
    const mine = queue ? queue.then(one) : one();
    queue = mine;
    void mine.then(() => queue === mine && (queue = null));
  };

  // ---- the kinds of control ----
  let controls = 0;
  const row = (sec, label, field, cls) => {
    const r = mk("label", "fp-r" + (cls ? " " + cls : ""));
    r.append(mk("span", "", label), field);
    sec.append(r);
    return r;
  };
  const name = (field, id, label) => {
    field.dataset.testid = `format-pane-${id}`;
    field.setAttribute("aria-label", label);
    controls++;
  };
  /**
   * A text box. `get(view)` is what it shows (a string), `command(text)` what a change sends (null: not a value),
   * `step(text, by)` the text an arrow key makes of it, `on(view)` whether it can be used.
   */
  const box = (id, label, { get, command, step, on, area, bad }) => {
    const input = mk(area ? "textarea" : "input");
    if (area) input.rows = 3;
    else input.type = "text";
    input.autocomplete = "off";
    input.spellcheck = !!area;
    name(input, id, label);
    let was = "";
    const typing = () => input.getRootNode().activeElement === input && input.value !== was;
    const commit = () => {
      if (input.disabled || input.value === was) return;
      const command_ = command(input.value);
      if (command_ == null) {
        error.textContent = bad || `${label}: type a number.`;
        input.value = was;
        return;
      }
      was = input.value;
      void run(command_);
    };
    input._commit = commit;
    input.addEventListener("blur", commit);
    input.addEventListener("keydown", (e) => {
      if (e.isComposing) return;
      if (e.key === "Enter" && !(area && e.shiftKey)) {
        e.preventDefault();
        commit();
        if (!area) input.select();
      } else if (e.key === "Escape" && input.value !== was) {
        e.preventDefault();
        e.stopPropagation();
        input.value = was;
        input.select();
      } else if (step && (e.key === "ArrowUp" || e.key === "ArrowDown") && !e.altKey && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        if (input.value === "" && was === "") return; // shapes that differ have no one value to step from
        input.value = step(input.value, (e.key === "ArrowUp" ? 1 : -1) * (e.shiftKey ? 10 : 1));
        commit();
      }
    });
    paints.push((v) => {
      input.disabled = on ? !on(v) : false;
      const text = get(v) ?? "";
      if (typing()) return;
      was = text;
      if (input.value !== text) {
        const all = input.getRootNode().activeElement === input && input.selectionStart === 0 && input.selectionEnd === input.value.length;
        input.value = text;
        if (all) input.select();
      }
    });
    return input;
  };
  const length = (id, label, key, group, make, o = {}) =>
    box(id, label, {
      get: (v) => shown((o.value || ((w) => (group ? w[group] && w[group][key] : w[key])))(v), '"'),
      command: (text) => (text.trim() ? make(text.trim()) : null),
      step: (text, n) => stepped(text, n * 0.1),
      on: o.on,
      bad: `${label}: type a length, like 2.5" or 6 cm.`,
    });
  const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, n));
  /** A number box, with a slider when it has a `range`. */
  const number = (sec, id, label, unit, get, make, { min, max, by = 1, on, range } = {}) => {
    const input = box(id, label, {
      get: (v) => shown(get(v), unit),
      command: (text) => {
        const n = typedNumber(text);
        return n == null ? null : make(clamp(n, min, max));
      },
      step: (text, n) => shown(clamp((typedNumber(text) ?? 0) + n * by, min, max), unit),
      on,
    });
    if (!range) return row(sec, label, input);
    const slider = mk("input");
    slider.type = "range";
    slider.min = String(min);
    slider.max = String(max);
    slider.tabIndex = -1; // the box beside it is the same setting from the keyboard
    slider.setAttribute("aria-label", `${label} slider`);
    let dragging = false;
    slider.addEventListener("input", () => {
      dragging = true;
      input.value = shown(slider.value, unit);
    });
    slider.addEventListener("change", () => {
      dragging = false;
      input._commit();
    });
    paints.push((v) => {
      slider.disabled = on ? !on(v) : false;
      if (!dragging) slider.value = String(get(v) ?? min);
    });
    const both = mk("span", "fp-sl");
    both.append(slider, input);
    return row(sec, label, both);
  };
  const choice = (sec, id, label, options, get, make, { on, other } = {}) => {
    const s = mk("select");
    name(s, id, label);
    // Shown when the shapes differ, or have something the list does not offer; never a choice.
    const blank = new Option("", "");
    blank.hidden = true;
    s.append(blank, ...options.map(([v, l]) => new Option(l, v)));
    s.addEventListener("change", () => {
      const command = s.value && make(s.value);
      if (command) void run(command);
      else paint();
    });
    paints.push((v) => {
      s.disabled = on ? !on(v) : false;
      const now = get(v);
      const known = options.some(([o]) => o === now);
      blank.textContent = known || now == null ? "" : (other && other[now]) || "Custom";
      s.value = known ? now : "";
    });
    return row(sec, label, s);
  };
  const check = (sec, id, label, get, make, on) => {
    const c = mk("input");
    c.type = "checkbox";
    name(c, id, label);
    c.addEventListener("change", () => void run(make(c.checked)));
    paints.push((v) => {
      c.disabled = on ? !on(v) : false;
      const now = get(v);
      c.checked = now === true;
      c.indeterminate = now == null;
    });
    const r = row(sec, label, c, "fp-c");
    r.prepend(c);
    return r;
  };
  /** A colour button: `make(value)`, when given, is the command for a pick instead of the menu's own. */
  const colour = (sec, id, label, kind, get, { on, make } = {}) => {
    const b = mk("button", "fp-col");
    b.type = "button";
    b.setAttribute("aria-haspopup", "menu");
    b.setAttribute("aria-expanded", "false");
    name(b, id, label);
    const chip = mk("i");
    b.append(chip, mk("span", "", "▾"));
    b.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      pickColor(b, kind, make);
    });
    paints.push((v) => {
      b.disabled = on ? !on(v) : false;
      const hex = get(v);
      chip.style.setProperty("--c", hex ? "#" + hex : "transparent");
      b.setAttribute("aria-label", hex ? `${label}: #${hex}` : label);
    });
    const r = mk("div", "fp-r");
    r.append(mk("span", "", label), b);
    sec.append(r);
    return r;
  };
  const section = (id, label, open, when) => {
    const d = mk("details", "fp-sec");
    d.open = open;
    d.dataset.testid = `format-pane-sec-${id}`;
    d.append(mk("summary", "", label));
    const inner = mk("div", "fp-in");
    d.append(inner);
    body.append(d);
    paints.push((v) => (d.hidden = !when(v)));
    return inner;
  };

  // ---- Size ----
  const size = section("size", "Size", true, (v) => v.sizable);
  row(size, "Height", length("height", "Height", "height", null, (t) => `format.height=${t}`));
  row(size, "Width", length("width", "Width", "width", null, (t) => `format.width=${t}`));
  number(size, "rotation", "Rotation", "°", (v) => v.rotation, (n) => `format.rotation=${n}`, { min: -3600, max: 3600 });
  check(size, "lock", "Lock aspect ratio", (v) => v.locked, () => "format.lock-aspect");

  // ---- Position ----
  const place = section("position", "Position", true, () => true);
  const origin = (v, axis) => (v[axis] == null ? null : v[axis] - (from === "center" ? (axis === "x" ? v.slideWidth : v.slideHeight) / 2 : 0));
  const at = (axis) => (t) => `format.position=${JSON.stringify({ [axis]: t, from })}`;
  row(place, "Horizontal", length("x", "Horizontal position", "x", null, at("x"), { value: (v) => origin(v, "x") }));
  row(place, "Vertical", length("y", "Vertical position", "y", null, at("y"), { value: (v) => origin(v, "y") }));
  const measure = mk("select");
  name(measure, "from", "Measure the position from");
  measure.append(new Option("Top left corner", "corner"), new Option("Center", "center"));
  measure.addEventListener("change", () => {
    from = measure.value;
    paint();
  });
  row(place, "From", measure);

  // ---- Fill ----
  const fill = section("fill", "Fill", true, (v) => v.fill);
  const solidFill = (v) => v.fill && v.fill.mode === "solid";
  choice(
    fill,
    "fill",
    "Fill",
    [["none", "No fill"], ["solid", "Solid fill"], ["gradient", "Gradient fill"], ["picture", "Picture fill…"]],
    (v) => v.fill && v.fill.mode,
    (k) => {
      if (k === "none") return "home.shape-fill=none";
      if (k === "gradient") return "format.gradient=light-down";
      if (k === "solid") return view.fill && view.fill.mode === "gradient" ? "format.gradient=none" : "home.shape-fill=scheme:accent1";
      // Asks for a file, which may never come: nothing waits for it.
      send("cmd", "format.picture-fill").catch((e) => (error.textContent = reason(e)));
      return null;
    },
    { other: { pattern: "Pattern fill" } },
  );
  colour(fill, "fill-color", "Color", "fill", (v) => v.fill && v.fill.color);
  const gradients = choice(fill, "gradient", "Direction", picks(FILL_GRADIENTS).filter(([g]) => g !== "none"), () => null, (g) => `format.gradient=${g}`);
  paints.push((v) => (gradients.hidden = !(v.fill && v.fill.mode === "gradient")));
  number(fill, "fill-transparency", "Transparency", "%", (v) => v.fill && v.fill.transparency, (n) => `format.transparency=${n}`, { min: 0, max: 100, range: 1, on: solidFill });

  // ---- Line ----
  const line = section("line", "Line", false, (v) => v.line);
  const drawn = (v) => v.line && v.line.mode !== "none";
  choice(line, "line", "Line", [["none", "No line"], ["solid", "Solid line"]], (v) => v.line && v.line.mode, (k) => (k === "none" ? "home.shape-outline=none" : "home.shape-outline=scheme:accent1"));
  colour(line, "line-color", "Color", "outline", (v) => v.line && v.line.color);
  number(line, "line-transparency", "Transparency", "%", (v) => v.line && v.line.transparency, (n) => `format.line-transparency=${n}`, { min: 0, max: 100, range: 1, on: drawn });
  number(line, "line-width", "Width", " pt", (v) => v.line && v.line.width, (n) => `home.shape-outline=weight:${n}`, { min: 0, max: 1584, by: 0.25, on: drawn });
  choice(line, "line-dash", "Dash type", picks(OUTLINE_DASHES), (v) => v.line && v.line.dash, (d) => `home.shape-dash=${d}`, { on: drawn });
  const ARROWS = [["none", "None"], ["triangle", "Arrow"], ["stealth", "Stealth arrow"], ["diamond", "Diamond"], ["oval", "Oval"], ["arrow", "Open arrow"]];
  for (const [end, label] of [["head", "Begin arrow"], ["tail", "End arrow"]]) {
    const r = choice(line, `arrow-${end}`, label, ARROWS, (v) => v.line && v.line[end], (a) => `home.shape-outline=arrows:${end}.type=${a}`, { on: drawn });
    paints.push((v) => (r.hidden = v.kind !== "line"));
  }

  // ---- Shadow ----
  const shadow = section("shadow", "Shadow", false, (v) => v.shadow);
  const cast = (v) => v.shadow && (v.shadow.type === "outer" || v.shadow.type === "inner");
  choice(shadow, "shadow", "Preset", picks(SHADOW_PRESETS), (v) => v.shadow && (v.shadow.type === "none" ? "none" : v.shadow.type && (v.shadow.preset || "custom")), (p) => `format.shadow=${p}`);
  colour(shadow, "shadow-color", "Color", "shadow", (v) => v.shadow && v.shadow.color, { on: cast, make: (value) => shadowCommand(view.shadow, colorArgs(value)) });
  const cast1 = (key) => [(v) => v.shadow && v.shadow[key], (n) => () => shadowCommand(view.shadow, { [key]: n })];
  number(shadow, "shadow-transparency", "Transparency", "%", ...cast1("transparency"), { min: 0, max: 100, range: 1, on: cast });
  number(shadow, "shadow-size", "Size", "%", ...cast1("size"), { min: 1, max: 200, range: 1, on: (v) => cast(v) && v.shadow.type === "outer" });
  number(shadow, "shadow-blur", "Blur", " pt", ...cast1("blur"), { min: 0, max: 100, range: 1, on: cast });
  number(shadow, "shadow-angle", "Angle", "°", ...cast1("angle"), { min: 0, max: 359.9, range: 1, on: cast });
  number(shadow, "shadow-distance", "Distance", " pt", ...cast1("distance"), { min: 0, max: 200, range: 1, on: cast });

  // ---- Text ----
  const text = section("text", "Text box", false, (v) => v.text);
  const t = (key) => (v) => v.text && v.text[key];
  colour(text, "text-color", "Text fill", "font", t("color"));
  colour(text, "text-outline", "Text outline", "textOutline", () => null);
  choice(text, "text-anchor", "Vertical alignment", [["top", "Top"], ["middle", "Middle"], ["bottom", "Bottom"]], t("anchor"), (a) => `home.align-text=${a}`);
  choice(text, "text-direction", "Text direction", [["horizontal", "Horizontal"], ["rotate-90", "Rotate all text 90°"], ["rotate-270", "Rotate all text 270°"], ["stacked", "Stacked"]], t("direction"), (d) => `home.text-direction=${d}`);
  choice(text, "text-autofit", "AutoFit", [["none", "Do not autofit"], ["shrink-text", "Shrink text on overflow"], ["resize-shape", "Resize shape to fit text"]], t("autofit"), (a) => `format.autofit=${a}`);
  for (const [side, label] of [["left", "Left margin"], ["right", "Right margin"], ["top", "Top margin"], ["bottom", "Bottom margin"]]) {
    // The command takes points; the box, like PowerPoint's, a length.
    const make = (typed) => {
      const pt = points(typed);
      return pt == null ? null : `format.text-margins=${JSON.stringify({ [side]: pt })}`;
    };
    row(text, label, length(`margin-${side}`, label, side, "text", make));
  }
  check(text, "text-wrap", "Wrap text in shape", t("wrap"), (on) => `format.wrap-text=${on ? "on" : "off"}`);
  number(text, "text-columns", "Columns", "", t("columns"), (n) => `home.columns=${Math.round(n)}`, { min: 1, max: 16 });

  // ---- Picture ----
  const picture = section("picture", "Picture corrections", true, (v) => v.picture);
  const p = (key) => (v) => v.picture && v.picture[key];
  number(picture, "brightness", "Brightness", "%", p("brightness"), (n) => `picture.corrections=${JSON.stringify({ brightness: n })}`, { min: -100, max: 100, range: 1 });
  number(picture, "contrast", "Contrast", "%", p("contrast"), (n) => `picture.corrections=${JSON.stringify({ contrast: n })}`, { min: -100, max: 100, range: 1 });
  number(picture, "picture-transparency", "Transparency", "%", p("transparency"), (n) => `picture.transparency=${n}`, { min: 0, max: 100, range: 1 });

  // ---- Alt text ----
  const alt = section("alt", "Alt text", false, () => true);
  row(alt, "Describe it for someone who cannot see it", box("alt", "Alt text", { get: (v) => v.alt, command: (value) => `format.alt-text=${JSON.stringify({ value })}`, area: true }), "fp-w");

  function paint() {
    const has = view.count > 0;
    body.hidden = !has;
    none.hidden = has;
    title.textContent = TITLES[view.kind] || "Format Shape";
    pane.setAttribute("aria-label", title.textContent);
    if (has) for (const f of paints) f(view);
  }

  /** Read the shapes again and show them; `always` also when nothing changed (a refused value goes back). */
  async function refresh(always) {
    const mine = ++seq;
    let data;
    try {
      data = await readFormat(el);
    } catch (e) {
      // A document swapped under the call is read again by its own load.
      if (!/disposed/.test(String(e && e.message))) el._emitError && el._emitError(e);
      return;
    }
    if (mine !== seq) return;
    const sig = JSON.stringify(data);
    if (!always && sig === lastSig) return;
    if (!always) error.textContent = "";
    lastSig = sig;
    view = data;
    paint();
  }

  let queued = false;
  const sync = () => {
    if (pane.hidden || queued) return;
    queued = true;
    setTimeout(() => {
      queued = false;
      if (!pane.hidden) void refresh();
    }, 30);
  };
  // A drag or an arrow key moves a shape without changing the ribbon, so the pane also looks after those.
  for (const type of ["nitro-load", "nitro-edit", "nitro-change", "pointerup", "keyup"]) el.addEventListener(type, (e) => e.composedPath().includes(pane) || sync(), { signal });
  // A press on the slide selects something else before the box it takes the focus from hears of it: what was typed
  // belongs to the shapes it was typed for.
  doc.addEventListener(
    "pointerdown",
    (e) => {
      const active = pane.getRootNode().activeElement;
      if (active && active._commit && pane.contains(active) && !e.composedPath().includes(pane)) active._commit();
    },
    { capture: true, signal },
  );
  // Keys and text in the pane are not the slide's (Delete would remove the shape), but Undo and Redo are the document's.
  pane.addEventListener("keydown", (e) => {
    e.stopPropagation();
    const key = e.key.toLowerCase();
    if ((e.ctrlKey || e.metaKey) && !e.altKey && (key === "z" || key === "y")) {
      e.preventDefault();
      void run(key === "y" || e.shiftKey ? "edit.redo" : "edit.undo");
    } else if (key === "escape" && !e.defaultPrevented) {
      e.preventDefault();
      leave && leave();
    }
  });
  for (const type of ["keyup", "keypress", "beforeinput", "input", "paste", "copy", "cut"]) pane.addEventListener(type, (e) => e.stopPropagation());
  paint();
  return { refresh, sync, show, pane, controls: () => controls };
}

/** A typed length in points: inches unless it says cm, mm or pt; null when it is not a length. */
export function points(typed) {
  const m = /^\s*(\d+(?:[.,]\d*)?|[.,]\d+)\s*("|in|cm|mm|pt)?\s*$/i.exec(typed);
  if (!m) return null;
  const per = { '"': 72, in: 72, cm: 72 / 2.54, mm: 72 / 25.4, pt: 1 }[(m[2] || "in").toLowerCase()];
  return Math.round(Number(m[1].replace(",", ".")) * per * 100) / 100;
}
