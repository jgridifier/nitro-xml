#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// Checks that every internal link (href, src, srcset-free) in the assembled Pages site resolves to a file,
// and that #fragments point at an id that exists in the target HTML page.
// Usage: node scripts/docs/check_site_links.mjs [site-dir=_site] [--skip=prefix,prefix]
//   --skip   comma-separated site-relative path prefixes whose pages are not scanned (default: none)
// Exits 1 when any link is broken. External (http, https, mailto, data, javascript) links are not fetched.
import { readFileSync, readdirSync, statSync, existsSync } from 'node:fs';
import { join, resolve, relative, dirname, sep } from 'node:path';

const args = process.argv.slice(2);
const skip = (args.find(a => a.startsWith('--skip=')) ?? '--skip=').slice(7).split(',').filter(Boolean);
const site = resolve(args.find(a => !a.startsWith('--')) ?? '_site');
if (!existsSync(site)) { console.error(`check_site_links: ${site} not found (run scripts/ci/pages.sh first)`); process.exit(2); }

const pages = [];
(function walk(d) {
  for (const e of readdirSync(d, { withFileTypes: true })) {
    const p = join(d, e.name);
    if (e.isDirectory()) walk(p);
    else if (e.name.endsWith('.html')) pages.push(p);
  }
})(site);

const idCache = new Map();
const idsOf = file => {
  if (!idCache.has(file)) {
    const html = readFileSync(file, 'utf8');
    idCache.set(file, new Set([...html.matchAll(/\b(?:id|name)="([^"]+)"/g)].map(m => m[1])));
  }
  return idCache.get(file);
};

function target(fromFile, url) {
  const [pathPart] = url.split('#');
  let f = pathPart === '' ? fromFile : pathPart.startsWith('/') ? join(site, pathPart) : resolve(dirname(fromFile), pathPart);
  if (existsSync(f) && statSync(f).isDirectory()) f = join(f, 'index.html');
  return f;
}

let checked = 0;
const broken = [];
for (const page of pages) {
  const rel = relative(site, page).split(sep).join('/');
  if (skip.some(s => rel.startsWith(s))) continue;
  const html = readFileSync(page, 'utf8').replace(/<!--[\s\S]*?-->/g, '').replace(/<script\b[^>]*>[\s\S]*?<\/script>/g, m => m.match(/^<script\b[^>]*>/)[0]);
  for (const m of html.matchAll(/\b(?:href|src)="([^"]*)"/g)) {
    const url = m[1].trim().replace(/&amp;/g, '&');
    if (!url || /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(url)) continue;
    checked++;
    const f = target(page, url.split('?')[0]);
    if (!f.startsWith(site) || !existsSync(f)) { broken.push(`${rel}: ${url} (no such file)`); continue; }
    const frag = url.includes('#') ? decodeURIComponent(url.split('#')[1]) : '';
    if (frag && f.endsWith('.html') && frag !== 'top' && !idsOf(f).has(frag)) broken.push(`${rel}: ${url} (no id "${frag}" in ${relative(site, f)})`);
  }
}
console.log(`check_site_links: ${pages.length} pages, ${checked} internal links checked, ${broken.length} broken`);
for (const b of broken) console.log(`  BROKEN ${b}`);
process.exit(broken.length ? 1 : 0);
