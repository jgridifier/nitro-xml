// Catches: a ribbon tab whose KeyTips clash or shadow each other (a one-letter tip that is the start of a longer one, so "F" would
// swallow "FF"), a fixed tip that no longer names a control (a renamed command silently losing its Office tip), or a fixed tip
// quietly replaced by an automatic one.
import test from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { CONTROL_TIPS, TAB_TIPS, assignTips, controlId } from "../lazy/ribbon/keytip-data.js";

const UNIT = { xlsx: "Sheet", docx: "Page", pptx: "Slide" };
const plain = (t) => t.replace(/ \(.*/, "");
const controls = (groups) => groups.flatMap((g) => [...g.big, ...g.rows.flat()]).filter((x) => !x.r);
const companion = (x) => x.l === "" || x.cls === "split-arrow" || x.sp === "arrow";
const entriesOf = (groups) => controls(groups).map((x) => ({ id: controlId(x), label: plain(x.t || x.l), skipAuto: companion(x) }));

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
        const entries = entriesOf(groups);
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
      const entries = entriesOf(tabs[name]);
      const tips = assignTips(entries, fixed);
      for (const [id, tip] of Object.entries(fixed)) {
        const at = entries.findIndex((e) => e.id === id);
        assert.ok(at >= 0, `${format} ${name}: no control ${id}`);
        assert.equal(tips[at], tip, `${format} ${name}: ${id}`);
      }
    }
  });
}
