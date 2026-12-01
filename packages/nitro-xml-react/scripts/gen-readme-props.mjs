#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// Regenerates the props/handle tables in README.md from
// packages/nitro-xml/wrapper-contract.json. `--check` fails if stale.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
export const README = join(HERE, "../README.md");
export const CONTRACT = join(HERE, "../../nitro-xml/wrapper-contract.json");
const BEGIN = "<!-- contract:begin -->";
const END = "<!-- contract:end -->";

const cell = (s) => String(s).replaceAll("|", "\\|");
const code = (s) => `\`${cell(s)}\``;

export function renderTables(c) {
  const rows = (list, f) => list.map(f).join("\n");
  return [
    "| Prop | Type | Notes |",
    "|------|------|--------|",
    rows([...c.props, ...c.events], (p) => `| ${code(p.name)} | ${code(p.type)} | ${cell(p.notes ?? "")} |`),
    "",
    "Ref handle (`NitroViewerHandle`):",
    "",
    "| Member | Type | Notes |",
    "|--------|------|--------|",
    rows(c.methods, (m) => `| ${code(m.name)} | ${code(m.type)} | ${cell(m.notes ?? "")} |`),
    "",
    ...c.deferred.map((d) => `Not yet exposed: ${code(d.name)} (element event ${code(d.element)}, blocked by ${d.blockedBy}).`),
  ].join("\n");
}

export function renderReadme(readme, contract) {
  const i = readme.indexOf(BEGIN);
  const j = readme.indexOf(END);
  if (i < 0 || j < i) throw new Error("README.md is missing the contract markers");
  return `${readme.slice(0, i + BEGIN.length)}\n${renderTables(contract)}\n${readme.slice(j)}`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const contract = JSON.parse(readFileSync(CONTRACT, "utf8"));
  const cur = readFileSync(README, "utf8");
  const next = renderReadme(cur, contract);
  if (process.argv.includes("--check")) {
    if (next !== cur) { console.error("README props table is stale: run node scripts/gen-readme-props.mjs"); process.exit(1); }
  } else writeFileSync(README, next);
}
