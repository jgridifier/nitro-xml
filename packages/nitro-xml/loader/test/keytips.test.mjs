// Catches: a ribbon tab whose KeyTips clash or shadow each other (a one-letter tip that is the start of a longer one, so "F" would
// swallow "FF"), a fixed tip that no longer names a control (a renamed command silently losing its Office tip), or a fixed tip
// quietly replaced by an automatic one.
import test from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { CONTROL_TIPS, FILE_TIPS, MENU_TIPS, TAB_TIPS, assignTips, controlId } from "../lazy/ribbon/keytip-data.js";

const UNIT = { xlsx: "Sheet", docx: "Page", pptx: "Slide" };
const plain = (t) => t.replace(/ \(.*/, "");
const controls = (groups) => groups.flatMap((g) => [...g.big, ...g.rows.flat()]).filter((x) => !x.r);
const companion = (x) => x.l === "" || x.cls === "split-arrow" || x.sp === "arrow";
// As keytips.js: the face of a big split button has no tip of its own where its arrow has Office's.
const entriesOf = (groups, fixed = {}) =>
  controls(groups).map((x, i, all) => ({ id: controlId(x), label: plain(x.t || x.l), skipAuto: companion(x) || (all[i + 1]?.cls === "split-arrow" && !!fixed[controlId(all[i + 1])]) }));
/** Every menu of a format, submenus included: `[where, its entries]`, without headings and bare values (font sizes). */
const menusOf = (tabs) => {
  const out = [];
  const walk = (where, m) => {
    const rows = m.filter((x) => !x.h && !x.tx);
    if (rows.length) out.push([where, rows]);
    for (const x of rows) if (x.m) walk(`${where} > ${x.l}`, x.m);
  };
  for (const [name, groups] of Object.entries(tabs)) for (const x of controls(groups)) if (x.m) walk(`${name} > ${x.l || x.t}`, x.m);
  return out;
};

const clashes = (tips) => {
  const seen = tips.filter(Boolean);
  const bad = [];
  for (const a of seen) for (const b of seen) if (a !== b && b.startsWith(a)) bad.push(`${a} is the start of ${b}`);
  if (new Set(seen).size !== seen.length) bad.push(`duplicate in ${seen.join(" ")}`);
  return bad;
};

for (const format of ["xlsx", "pptx", "docx"]) {
  for (const edit of [true, false]) {
    const tabs = tabsFor(format, UNIT[format], edit);
    test(`${format}${edit ? " editor" : " viewer"}: every tab's tips are unique and prefix-free`, () => {
      for (const [name, groups] of Object.entries(tabs)) {
        const entries = entriesOf(groups, CONTROL_TIPS[format]?.[name]);
        const tips = assignTips(entries, CONTROL_TIPS[format]?.[name]);
        assert.deepEqual(clashes(tips), [], `${format} ${name}`);
        entries.forEach((e, i) => assert.ok(tips[i] || e.skipAuto, `${format} ${name}: ${e.id} has no tip`));
      }
      // The strip itself: File and every tab, including the contextual ones that exist only in their context.
      const names = ["File", ...Object.keys(tabs)];
      const tabTips = assignTips(names.map((n) => ({ id: n, label: n })), TAB_TIPS);
      assert.deepEqual(clashes(tabTips), [], `${format} tab strip`);
      assert.ok(tabTips.every(Boolean));
    });
  }
  test(`${format}: every fixed control tip names a control of its tab and is the tip that control gets`, () => {
    const tabs = tabsFor(format, UNIT[format], true);
    for (const [name, fixed] of Object.entries(CONTROL_TIPS[format])) {
      assert.ok(tabs[name], `${format} has no tab ${name}`);
      const entries = entriesOf(tabs[name], fixed);
      const tips = assignTips(entries, fixed);
      for (const [id, tip] of Object.entries(fixed)) {
        const at = entries.findIndex((e) => e.id === id);
        assert.ok(at >= 0, `${format} ${name}: no control ${id}`);
        assert.equal(tips[at], tip, `${format} ${name}: ${id}`);
      }
    }
  });
  // Catches: two entries of a ribbon menu on one letter (one can never be run), an entry with no letter, a letter table that
  // names an entry no menu has (a renamed command), and one whose letter another entry of its menu took.
  test(`${format}: every ribbon menu's entries have their own letters, Office's where the table has them`, () => {
    const menus = menusOf(tabsFor(format, UNIT[format], true));
    const used = new Set();
    for (const [where, rows] of menus) {
      // The gallery menus (table, slicer and pivot styles) are tiles without tips; their other entries are checked here.
      const entries = rows.filter((x) => !x.sw && !/^home\.cf-(bar|scale|icons)-/.test(x.c || "")).map((x) => ({ id: controlId(x), label: x.l }));
      const tips = assignTips(entries, MENU_TIPS[format]);
      assert.deepEqual(clashes(tips), [], `${format} ${where}`);
      entries.forEach((e, i) => {
        assert.ok(tips[i], `${format} ${where}: ${e.id} has no letter`);
        const want = MENU_TIPS[format][e.id];
        if (want) assert.equal(tips[i], want, `${format} ${where}: ${e.id}`);
        used.add(e.id);
      });
    }
    // Not in the tables of commands.js: the colour menus' own entries (color-menu.js) and the frozen sheet's first entry.
    const elsewhere = ["color-more", "view.unfreeze-panes"];
    for (const id of Object.keys(MENU_TIPS[format])) assert.ok(used.has(id) || elsewhere.includes(id), `${format}: no menu has ${id}`);
  });
}

test("the keys people know from Excel and PowerPoint", () => {
  // Catches: a letter of the tables changed by accident: these are typed from memory, not read off the badges.
  const x = { ...CONTROL_TIPS.xlsx.Home, ...CONTROL_TIPS.xlsx.View };
  const at = (control, entry) => [x[control], MENU_TIPS.xlsx[entry]].join(" ");
  assert.equal(at("cells.format", "format.autofit-columns"), "O I");
  assert.equal(at("borders-menu", "home.border-top"), "B P");
  assert.equal(at("freeze-panes", "view.freeze-panes"), "F F");
  assert.equal(at("paste-options", "home.paste-values"), "V V");
  assert.equal(at("merge-menu", "home.merge-center"), "M C");
  assert.equal([CONTROL_TIPS.pptx.Home.arrange, ...MENU_TIPS.pptx["arrange.align-left"]].join(" "), "G A L");
  assert.deepEqual(clashes(Object.values(FILE_TIPS)), []);
});
