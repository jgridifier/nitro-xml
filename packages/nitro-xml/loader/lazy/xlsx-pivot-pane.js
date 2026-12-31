// SPDX-License-Identifier: MIT
/**
 * The PivotTable Fields pane (#624), laid out as in Excel: the fields of the data with a check each, over the four areas
 * Filters, Columns, Rows and Values. A field is put to use by its check, by dragging it into an area, or from its menu
 * (right-click, or the arrow on it); every change is worked out at once and is one undo step. Lazy; mounted by the ribbon.
 */
import { calculatedField, fieldMenu, FUNCTIONS, groupField, query, tell, valueSettings } from "./xlsx-pivot-tools.js";
import { undoKey } from "./undo-key.js";
import { cleanMessage } from "./xlsx-dialog-kit.js";

const mk = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};
export const AREAS = [
  ["filters", "Filters"],
  ["columns", "Columns"],
  ["rows", "Rows"],
  ["values", "Values"],
];
const CSS = `
.pv-pane{width:272px;-webkit-user-select:none;user-select:none}
.pv-find{-webkit-user-select:text;user-select:text}
.pv-hint{margin:0;padding:8px 12px 4px;font-size:var(--t-sm);color:var(--mut)}
.pv-find{margin:0 12px 6px;font:inherit;font-size:var(--t-sm);padding:4px 6px;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg);color:inherit}
.pv-fields{flex:1 1 40%;min-height:72px;overflow-y:auto;list-style:none;margin:0;padding:0 6px 4px}
.pv-f{display:flex;align-items:center;gap:6px;padding:0 4px 0 6px;border-radius:var(--r);touch-action:none;cursor:grab}
.pv-f:hover{background:color-mix(in srgb,var(--fg) 10%,transparent)}
.pv-f label{flex:1;min-width:0;display:flex;align-items:center;gap:6px;padding:4px 0;cursor:inherit;font-size:var(--t-sm)}
.pv-f label span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pv-f.pv-on label span{font-weight:600}
.pv-f input{accent-color:var(--acc);margin:0;flex:none}
.pv-areas{flex:1 1 60%;min-height:180px;display:grid;grid-template-columns:1fr 1fr;grid-template-rows:1fr 1fr;gap:6px;padding:0 8px 8px}
.pv-area{display:flex;flex-direction:column;min-height:0;min-width:0;border:1px solid var(--bd);border-radius:var(--r);background:var(--bg)}
.pv-area h3{margin:0;padding:4px 8px;font-size:var(--t-xs);font-weight:600;color:var(--mut);border-bottom:1px solid var(--bd)}
.pv-area ul{flex:1;min-height:24px;overflow-y:auto;list-style:none;margin:0;padding:3px}
.pv-area.pv-over{border-color:var(--acc);box-shadow:inset 0 0 0 1px var(--acc)}
.pv-chip{box-sizing:border-box;display:flex;align-items:center;width:100%;margin:0 0 3px;padding:3px 6px;gap:4px;font:inherit;font-size:var(--t-sm);text-align:left;color:inherit;background:var(--tabs);border:1px solid var(--bd);border-radius:var(--r);cursor:grab;touch-action:none}
.pv-chip span{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pv-chip::after{content:"";flex:none;border:4px solid transparent;border-top-color:currentColor;border-bottom-width:0}
.pv-chip:hover,.pv-chip[aria-expanded=true]{border-color:var(--acc)}
.pv-chip.pv-sigma{cursor:default;opacity:.75}
.pv-chip.pv-sigma::after{display:none}
.pv-more{all:unset;flex:none;width:20px;height:20px;display:grid;place-items:center;border-radius:var(--r);cursor:pointer;opacity:0}
.pv-more::after{content:"";border:4px solid transparent;border-top-color:currentColor;border-bottom-width:0}
.pv-f:hover .pv-more,.pv-more:focus-visible,.pv-more[aria-expanded=true]{opacity:1}
.pv-more:hover{background:color-mix(in srgb,var(--fg) 15%,transparent)}
.pv-line{height:2px;margin:0 2px 1px;background:var(--acc);border-radius:1px}
.pv-ghost{position:absolute;z-index:60;pointer-events:none;padding:3px 8px;font-size:var(--t-sm);color:var(--fg);background:var(--bg);border:1px solid var(--acc);border-radius:var(--r);box-shadow:var(--sh)}
.pv-menu{position:absolute;z-index:60;min-width:200px;max-height:calc(100% - 16px);overflow:auto;padding:4px 0;color:var(--fg);background:var(--bg);border:1px solid var(--bd);border-radius:var(--r);box-shadow:var(--sh);font-size:var(--t-sm)}
.pv-menu button{all:unset;box-sizing:border-box;display:block;width:100%;padding:5px 14px;cursor:pointer}
.pv-menu button:hover:not(:disabled),.pv-menu button:focus-visible{background:color-mix(in srgb,var(--fg) 12%,transparent)}
.pv-menu button:disabled{opacity:.5;cursor:default}
.pv-menu hr{margin:4px 0;border:0;border-top:1px solid var(--bd)}
.pv-note{padding:12px;margin:0;font-size:var(--t-sm)}
@media (pointer:coarse){.pv-more{opacity:1}}
`;

/** The areas as `setPivotTable` takes them. */
export const areasOf = (info) => ({
  filters: [...info.filters],
  columns: [...info.columns],
  rows: [...info.rows],
  values: info.values.map((v) => ({ ...v })),
});
const fieldIn = (area, x) => (area === "values" ? x.field : x);

/**
 * The areas after a field is dropped. `from` is where it was taken (null from the list of fields), `to` where it goes
 * (null: off the report). A field stands on one of Filters, Columns and Rows; Values takes it any number of times.
 */
export function moved(info, { field, from, to }) {
  const next = areasOf(info);
  let taken = null;
  let at = to ? to.index : 0;
  if (from) {
    [taken] = next[from.area].splice(from.index, 1);
    if (to && to.area === from.area && from.index < at) at -= 1;
  }
  if (!to) return next;
  if (to.area === "values") {
    const was = from && from.area === "values" ? taken : { field };
    next.values.splice(Math.min(at, next.values.length), 0, was);
    return next;
  }
  for (const area of ["filters", "columns", "rows"]) {
    const had = next[area].indexOf(field);
    if (had < 0) continue;
    next[area].splice(had, 1);
    if (area === to.area && had < at) at -= 1;
  }
  next[to.area].splice(Math.min(at, next[to.area].length), 0, field);
  return next;
}
/**
 * A column of dates put in rows or columns is grouped by itself, as in Excel: by years, quarters and months, or by months
 * within one year. Moving it from one to the other keeps what a person chose.
 */
export function autoGroup(info, { field, from, to }) {
  const f = info.fields[field];
  if (!to || (to.area !== "rows" && to.area !== "columns") || !f.dates?.length || f.group.length) return {};
  if ((from && from.area !== "values") || info.rows.includes(field) || info.columns.includes(field) || info.filters.includes(field)) return {};
  return { group: { [f.name]: f.dates } };
}
/** Where a ticked field goes, as in Excel: numbers are added up, anything else makes rows. */
export const homeOf = (f) => (f.numeric ? "values" : "rows");

export function mountPivotPane({ pane, el, root }) {
  const style = mk("style");
  style.textContent = CSS;
  pane.classList.add("pv-pane");
  pane.innerHTML =
    '<div class="sp-head"><strong>PivotTable Fields</strong><span class="sp-gap"></span><button type="button" class="cm-x" aria-label="Close PivotTable Fields" data-testid="pivot-pane-close">×</button></div>' +
    '<p class="pv-note" role="status" hidden></p>' +
    '<p class="pv-hint">Choose fields to add to the report:</p><input type="search" class="pv-find" placeholder="Search" aria-label="Search fields" data-testid="pivot-field-search">' +
    '<ul class="pv-fields" aria-label="Fields" data-testid="pivot-fields"></ul>' +
    '<p class="pv-hint">Drag fields between these areas:</p><div class="pv-areas"></div>';
  pane.prepend(style);
  const $ = (s) => pane.querySelector(s);
  const [list, find, note, box] = [$(".pv-fields"), $(".pv-find"), $(".pv-note"), $(".pv-areas")];
  const areas = {};
  for (const [id, label] of AREAS) {
    const a = mk("section", "pv-area");
    a.dataset.area = id;
    a.dataset.testid = `pivot-area-${id}`;
    const h = mk("h3", null, label);
    h.id = `pv-h-${id}`;
    const ul = mk("ul");
    ul.setAttribute("aria-labelledby", h.id);
    a.append(h, ul);
    box.append(a);
    areas[id] = ul;
  }
  let info = null;
  let sheet = 0;
  let drawnFor = "";
  let turn = 0;
  // The pane's keys are its own: Delete here is not Delete in the sheet. Undo is the document's.
  pane.addEventListener("keydown", (e) => void (undoKey(el, e, busy) || e.stopPropagation()));

  const spec = () => ({ command: "setPivotTable", sheet, pivot: info.name });
  let busy = Promise.resolve();
  /** Changes run one after the other, each on the areas the one before left. */
  const send = (more, focus) => {
    busy = busy.then(async () => {
      if (!info) return;
      const spare = typeof more === "function" ? more() : more;
      if (!spare) return;
      await tell(el, { ...spec(), ...spare });
      await refresh();
      focus && pane.querySelector(focus)?.focus();
    });
    return busy;
  };
  const drop = (m, focus) => send(() => ({ ...moved(info, m), ...autoGroup(info, m) }), focus);

  // ---- menus ----
  let menu = null;
  const closeMenu = (back) => {
    if (!menu) return;
    const { node, opener } = menu;
    menu = null;
    node.remove();
    opener.setAttribute("aria-expanded", "false");
    // The list may have been drawn anew under the menu: the button of the same field then.
    back && (opener.isConnected ? opener : pane.querySelector(`[data-testid="${opener.dataset.testid}"]`))?.focus();
  };
  const onAway = (e) => menu && !e.composedPath().includes(menu.node) && !e.composedPath().includes(menu.opener) && closeMenu(false);
  document.addEventListener("pointerdown", onAway, true);
  /** `stays`: a field's menu holds while the report it is about is worked out again; a chip may have moved by then. */
  function openMenu(opener, items, stays) {
    closeMenu(false);
    const node = mk("div", "pv-menu");
    node.setAttribute("role", "menu");
    node.dataset.testid = "pivot-chip-menu";
    for (const it of items) {
      if (!it) {
        node.append(mk("hr"));
        continue;
      }
      const [label, run, off] = it;
      const b = mk("button", null, label);
      b.type = "button";
      b.setAttribute("role", "menuitem");
      b.disabled = !!off;
      b.addEventListener("click", () => {
        closeMenu(true);
        run();
      });
      node.append(b);
    }
    node.addEventListener("keydown", (e) => {
      e.stopPropagation();
      const all = [...node.querySelectorAll("button:not(:disabled)")];
      const at = all.indexOf(e.target);
      const to = { ArrowDown: at + 1, ArrowUp: at - 1 + all.length, Home: 0, End: all.length - 1 }[e.key];
      if (to !== undefined) all[to % all.length].focus();
      else if (e.key === "Escape") closeMenu(true);
      else if (e.key === "Tab") return closeMenu(false);
      else return;
      e.preventDefault();
    });
    root.append(node);
    // Placed inside the frame: it clips what hangs out of it.
    const [r, b] = [opener.getBoundingClientRect(), root.getBoundingClientRect()];
    const below = r.bottom - b.top + 2;
    node.style.left = `${Math.max(8, Math.min(r.left - b.left, b.width - node.offsetWidth - 8))}px`;
    node.style.top = `${below + node.offsetHeight > b.height ? Math.max(8, r.top - b.top - node.offsetHeight - 2) : below}px`;
    opener.setAttribute("aria-expanded", "true");
    menu = { node, opener, stays };
    node.querySelector("button:not(:disabled)")?.focus();
  }
  const end = (area) => ({ area, index: info[area].length });
  const usedIn = (f) => ["filters", "columns", "rows"].find((a) => info[a].includes(f));
  const filterItems = (f, anchor) => fieldMenu(el, { pivot: info.name, sheet, fields: [f], anchor }).then(refresh);
  /** A press on the button of an open menu closes it. */
  const toggleMenu = (opener, items, stays) => (menu && menu.opener === opener ? closeMenu(true) : openMenu(opener, items(), stays));

  function fieldChoices(f, opener) {
    const anchor = opener.getBoundingClientRect();
    // A calculated field has no items to list: it goes in Values only.
    const { formula, name } = info.fields[f];
    if (formula != null) {
      return [
        ["Add to Values", () => drop({ field: f, to: end("values") })],
        null,
        ["Change Formula...", () => calculatedField(el, spec(), info, name).then(refresh)],
        ["Delete Field", () => send({ calculated: { [name]: null } })],
      ];
    }
    return [
      ["Add to Filters", () => drop({ field: f, to: end("filters") })],
      ["Add to Columns", () => drop({ field: f, to: end("columns") })],
      ["Add to Rows", () => drop({ field: f, to: end("rows") })],
      ["Add to Values", () => drop({ field: f, to: end("values") })],
      null,
      ["Filter and sort...", () => filterItems(f, anchor), !usedIn(f)],
      ...groupChoices(f),
    ];
  }
  /** Group and Ungroup, for a column of dates or numbers and for the fields its groups made. */
  function groupChoices(f) {
    const base = info.fields[f].groupOf ?? f;
    const { name, canGroup, group, steps, numbers } = info.fields[base];
    if (!canGroup) return [];
    const what = steps || numbers ? "Numbers" : "Dates";
    return [
      [`Group ${what}...`, () => groupField(el, spec(), info, f).then(refresh)],
      ...(group.length || steps ? [[`Ungroup ${what}`, () => send({ group: { [name]: [] } })]] : []),
    ];
  }
  function chipChoices(area, index, opener) {
    const f = fieldIn(area, info[area][index]);
    const last = info[area].length - 1;
    const from = { area, index };
    const chip = (a, i) => `[data-area="${a}"] [data-index="${i}"]`;
    const go = (to) => () => drop({ field: f, from, to: { area, index: to } }, chip(area, Math.min(to > index ? to - 1 : to, last)));
    const others = AREAS.filter(([a]) => a !== area && info.fields[f].formula == null).map(([a, l]) => [`Move to ${l}`, () => drop({ field: f, from, to: end(a) }, chip(a, info[a].length))]);
    return [
      ["Move Up", go(index - 1), index === 0],
      ["Move Down", go(index + 2), index === last],
      ["Move to Beginning", go(0), index === 0],
      ["Move to End", go(last + 1), index === last],
      null,
      ...others,
      ...(others.length ? [null] : []),
      area === "values" ? ["Value Field Settings...", () => settings(index)] : ["Filter and sort...", () => filterItems(f, opener.getBoundingClientRect())],
      ...(area === "values" ? [] : groupChoices(f)),
      ["Remove Field", () => drop({ field: f, from })],
    ];
  }
  async function settings(index) {
    const next = await valueSettings(el, info, index);
    if (!next) return;
    const values = areasOf(info).values;
    values[index] = next;
    await send({ values });
  }

  // ---- drawing ----
  function chip(area, x, index) {
    const f = fieldIn(area, x);
    const b = mk("button", "pv-chip");
    b.type = "button";
    b.dataset.index = String(index);
    b.dataset.testid = `pivot-chip-${area}-${index}`;
    const name = area === "values" ? x.name : info.fields[f].name;
    b.append(mk("span", null, name));
    b.title = name;
    b.setAttribute("aria-haspopup", "menu");
    b.setAttribute("aria-expanded", "false");
    const said = area === "values" ? ` (${(FUNCTIONS.find((i) => i[0] === x.function) || ["", x.function])[1]})` : "";
    b.setAttribute("aria-label", `${name}${said}, ${index + 1} of ${info[area].length} in ${AREAS.find((a) => a[0] === area)[1]}`);
    b.addEventListener("click", () => !dragged && toggleMenu(b, () => chipChoices(area, index, b)));
    b.addEventListener("keydown", (e) => {
      const step = { ArrowUp: -1, ArrowDown: 1 }[e.key];
      if (e.key === "Delete" || e.key === "Backspace") void drop({ field: f, from: { area, index } }, ".pv-find");
      else if (step && e.altKey) {
        const to = index + step;
        if (to >= 0 && to < info[area].length) void drop({ field: f, from: { area, index }, to: { area, index: step > 0 ? to + 1 : to } }, `[data-area="${area}"] [data-index="${to}"]`);
      } else return;
      e.preventDefault();
    });
    draggable(b, () => ({ field: f, name, from: { area, index } }));
    const li = mk("li");
    li.append(b);
    return li;
  }
  function draw() {
    const want = find.value.trim().toLowerCase();
    const held = root.getRootNode().activeElement;
    const focused = held && pane.contains(held) && held.dataset.testid;
    list.replaceChildren(
      ...info.fields
        .map((f, i) => [f, i])
        .filter(([f]) => f.name.toLowerCase().includes(want))
        .map(([f, i]) => {
          const on = !!usedIn(i) || info.values.some((v) => v.field === i);
          const li = mk("li", `pv-f${on ? " pv-on" : ""}`);
          const label = mk("label");
          const c = mk("input");
          c.type = "checkbox";
          c.checked = on;
          c.dataset.testid = `pivot-field-${i}`;
          label.append(c, mk("span", null, f.name + (f.filtered ? " (filtered)" : "")));
          label.title = f.name;
          const more = mk("button", "pv-more");
          more.type = "button";
          more.setAttribute("aria-label", `${f.name}: more`);
          more.setAttribute("aria-haspopup", "menu");
          more.setAttribute("aria-expanded", "false");
          more.dataset.testid = `pivot-field-more-${i}`;
          more.addEventListener("click", () => toggleMenu(more, () => fieldChoices(i, more), true));
          let asked = false;
          li.addEventListener("contextmenu", (e) => {
            asked = true;
            e.preventDefault();
            openMenu(more, fieldChoices(i, more), true);
          });
          // A right press is for the menu alone: in Safari a label takes the end of it for a click and unticks its field.
          for (const type of ["pointerdown", "keydown"]) li.addEventListener(type, () => (asked = false), true);
          for (const type of ["click", "auxclick"]) {
            li.addEventListener(
              type,
              (e) => {
                if (!asked && !e.button) return;
                asked = false;
                e.preventDefault();
                e.stopPropagation();
              },
              true,
            );
          }
          c.addEventListener("change", () => {
            if (c.checked) return void drop({ field: i, to: end(homeOf(f)) });
            // Unticked, it leaves the report wherever it stands.
            const next = areasOf(info);
            for (const a of ["filters", "columns", "rows"]) next[a] = next[a].filter((x) => x !== i);
            next.values = next.values.filter((v) => v.field !== i);
            void send(next);
          });
          draggable(li, () => ({ field: i, name: f.name, from: null }));
          li.append(label, more);
          return li;
        }),
    );
    if (!list.children.length) list.append(mk("li", "pv-hint", "No field has that name."));
    for (const [id] of AREAS) {
      const chips = info[id].map((x, i) => chip(id, x, i));
      // Several values stand side by side under the columns; Excel shows that as a chip of its own.
      if (id === "columns" && info.values.length > 1) {
        const s = mk("div", "pv-chip pv-sigma");
        s.append(mk("span", null, "Σ Values"));
        const li = mk("li");
        li.append(s);
        chips.push(li);
      }
      areas[id].replaceChildren(...chips);
    }
    if (focused) pane.querySelector(`[data-testid="${focused}"]`)?.focus();
  }
  find.addEventListener("input", () => info && draw());

  // ---- dragging, with a mouse, a pen or a finger ----
  let dragged = false;
  function draggable(node, what) {
    node.addEventListener("pointerdown", (down) => {
      if (down.button !== 0 || (down.target.closest(".pv-more") && node !== down.target)) return;
      const item = what();
      let ghost = null;
      let to = null;
      const line = mk("li", "pv-line");
      dragged = false;
      const over = (x, y) => {
        for (const [id] of AREAS) {
          const s = areas[id].parentElement;
          const r = s.getBoundingClientRect();
          const inside = x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
          s.classList.toggle("pv-over", inside);
          if (!inside) continue;
          const chips = [...areas[id].querySelectorAll("button.pv-chip")];
          const before = chips.findIndex((c) => {
            const b = c.getBoundingClientRect();
            return y < b.top + b.height / 2;
          });
          const index = before < 0 ? chips.length : before;
          const next = chips[index]?.parentElement || areas[id].querySelector(".pv-sigma")?.parentElement || null;
          if (line.parentElement !== areas[id] || line.nextSibling !== next) areas[id].insertBefore(line, next);
          return { area: id, index };
        }
        line.remove();
        return null;
      };
      const move = (e) => {
        if (!ghost) {
          if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 5) return;
          closeMenu(false);
          dragged = true;
          ghost = mk("div", "pv-ghost", item.name);
          root.append(ghost);
        }
        const b = root.getBoundingClientRect();
        ghost.style.left = `${e.clientX - b.left + 10}px`;
        ghost.style.top = `${e.clientY - b.top + 8}px`;
        to = over(e.clientX, e.clientY);
      };
      const finish = (e) => {
        removeEventListener("pointermove", move, true);
        removeEventListener("pointerup", finish, true);
        removeEventListener("pointercancel", finish, true);
        removeEventListener("keydown", escape, true);
        line.remove();
        for (const [id] of AREAS) areas[id].parentElement.classList.remove("pv-over");
        if (!ghost) return;
        ghost.remove();
        // The click that ends a drag is not a press on the chip or the check.
        addEventListener("click", swallow, true);
        setTimeout(() => {
          removeEventListener("click", swallow, true);
          dragged = false;
        }, 0);
        if (e.type !== "pointerup") return;
        // Let go outside the areas, a chip leaves the report; a field from the list was never in it.
        if (to || item.from) void drop({ field: item.field, from: item.from, to });
      };
      const swallow = (e) => {
        e.preventDefault();
        e.stopPropagation();
      };
      const escape = (e) => {
        if (e.key !== "Escape") return;
        swallow(e);
        finish(e);
      };
      addEventListener("pointermove", move, true);
      addEventListener("pointerup", finish, true);
      addEventListener("pointercancel", finish, true);
      addEventListener("keydown", escape, true);
    });
  }

  /** Ask the engine what the report under the active cell holds, and draw it. */
  async function refresh() {
    const mine = ++turn;
    let next;
    try {
      next = await query(el, { tool: "pivot", ...(info ? { pivot: info.name } : {}) });
    } catch {
      // The report was renamed or removed: the one under the active cell, if there is one.
      next = await query(el, { tool: "pivot" }).catch(() => null);
    }
    if (mine !== turn) return;
    info = next && !next.blocked ? next : null;
    sheet = next ? next.sheet : 0;
    note.hidden = !!info;
    note.textContent = next && next.blocked ? cleanMessage(next.blocked) : "Select a cell in a PivotTable to see its fields.";
    for (const n of [list, find, box, ...pane.querySelectorAll(".pv-hint")]) n.hidden = !info;
    if (info) draw();
  }

  return {
    /** What the grid says about the active cell; the pane is asked again only when that changed. */
    sync(state) {
      const key = state ? JSON.stringify(state) : "";
      if (key === drawnFor) return;
      const same = !!drawnFor && !!state && JSON.parse(drawnFor).name === state.name;
      if (drawnFor && state && !same) info = null;
      drawnFor = key;
      if (!same || !menu?.stays) closeMenu(false);
      if (state) refresh().catch((e) => el._emitError(e));
      else info = null;
    },
    destroy() {
      closeMenu(false);
      document.removeEventListener("pointerdown", onAway, true);
    },
  };
}
