// SPDX-License-Identifier: MIT
// Catches: missing runtime exports or accidental source/test/secret files in npm tarballs.
import assert from 'node:assert/strict';
import { existsSync, readFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';

// Usage: npm_pack_check.mjs [outdir] [--require-all]
// Packages come from scripts/ci/publish_packages.json; every release shares the repo-root VERSION.
// A listed package whose directory has not landed yet is reported PENDING; --require-all makes that an error.
// Only `npm pack --dry-run` runs here: nothing is ever published.
const args = process.argv.slice(2);
const requireAll = args.includes('--require-all');
const root = resolve(process.env.NITRO_PACK_ROOT || '.');
const out = resolve(args.find(a => !a.startsWith('--')) || '/tmp/nitro-pack-check');
const manifest = JSON.parse(readFileSync(resolve(process.env.NITRO_PACK_MANIFEST || 'scripts/ci/publish_packages.json')));
const coreVersion = readFileSync(resolve(root, 'VERSION'), 'utf8').trim();
assert.match(coreVersion, /^\d+\.\d+\.\d+$/, `VERSION is not a plain release semver: ${coreVersion}`);
mkdirSync(out, { recursive: true });
const pending = [];
for (const entry of manifest.npm) {
  const dir = entry.dir;
  const cwd = resolve(root, 'packages', dir);
  if (!existsSync(`${cwd}/package.json`)) {
    pending.push(entry.name);
    console.log(`PENDING ${entry.name}: packages/${dir} is not in the tree yet`);
    continue;
  }
  const pkg = JSON.parse(readFileSync(`${cwd}/package.json`));
  const raw = execFileSync('npm', ['pack', '--dry-run', '--json'], { cwd, encoding: 'utf8' });
  const [pack] = JSON.parse(raw);
  const files = new Set(pack.files.map(f => f.path));
  assert.equal(pkg.name, entry.name, `${dir} package name`);
  const allowed = entry.kind === 'core'
    ? /^(?:package\.json|index\.(?:js|d\.ts)|README\.md|LICENSE(?:-THIRD-PARTY)?|NOTICE|agent\/(?:(?:index|tools|mcp)\.(?:js|d\.ts)|tools\.json)|theme\/index\.(?:js|d\.ts)|pkg\/nitro_xml_wasm(?:_bg\.wasm)?\.(?:js|d\.ts)|pkg\/nitro_xml_wasm_bg\.wasm|loader\/(?:[\w/-]+\.(?:js|d\.ts)|(?:lazy\/)?README\.md|lazy\/dict\/(?:en-US(?:\.LICENSE)?\.txt|SOURCE\.json))|styles\/xlsx-grid(?:-css\.(?:js|d\.ts)|\.css))$/
    : /^(?:package\.json|README\.md|LICENSE|dist\/[\w.\/-]+\.(?:m?js|cjs|d\.ts|css))$/;
  for (const file of files) {
    // A source-shipping wrapper (Svelte compiles in the consumer's bundler) may ship src/ components only.
    if (entry.shipsSource && /^src\/[\w.-]+\.(?:svelte|js|d\.ts)$/.test(file)) continue;
    assert.ok(allowed.test(file), `Unexpected package file: ${file}`);
    assert.ok(!/(^|\/)(test|tests|fixtures|src|node_modules)(\/|$)|\.map$|\.env|\.pem$|\.key$/i.test(file), file);
  }
  const check = value => {
    if (typeof value === 'string' && value.startsWith('./') && !value.includes('*'))
      assert.ok(files.has(value.slice(2)), `Missing export ${value}`);
    else if (value && typeof value === 'object') Object.values(value).forEach(check);
  };
  check(pkg.exports);
  for (const key of ['main', 'module', 'types']) check(pkg[key]);
  if (entry.kind === 'core') {
    // Every JS export needs a types condition (#637) and CSS imports must survive webpack tree-shaking.
    for (const [key, value] of Object.entries(pkg.exports)) {
      if (typeof value === 'object') assert.ok(value.types, `export ${key} has no types condition`);
    }
    assert.ok(pkg.sideEffects.includes('./styles/*.css'), 'sideEffects must keep ./styles/*.css');
  }
  for (const file of ['README.md', 'LICENSE']) assert.ok(files.has(file), `${pkg.name}: tarball lacks ${file}`);
  assert.equal(pkg.license, 'MIT', `${pkg.name}: license`);
  assert.ok(Array.isArray(pkg.files) && pkg.files.length > 0, `${pkg.name}: package.json needs a files allowlist`);
  assert.ok(pkg.exports && typeof pkg.exports === 'object', `${pkg.name}: package.json needs exports`);
  assert.ok(pkg.types || (pkg.exports['.'] && pkg.exports['.'].types), `${pkg.name}: package.json needs types`);
  assert.equal(pkg.version, coreVersion, `${dir} version must match VERSION ${coreVersion}`);
  assert.equal(pack.version, pkg.version, `${dir} packed version differs from package.json`);
  if (entry.kind === 'core') {
    for (const file of ['NOTICE', 'LICENSE-THIRD-PARTY', 'pkg/nitro_xml_wasm_bg.wasm']) assert.ok(files.has(file), file);
    // Sanity bound on the whole tarball (wasm plus loader), not the shipped-size budget, which
    // bundle_budget.sh gates on brotli bytes. 20 MiB (Jared, Dec 14): main reached 15.6 MB with the Word and
    // PowerPoint merges (#698), and the table styles add more; a jump of several MB past this still means a stray file.
    assert.ok(pack.unpackedSize < 20 * 1024 * 1024, `Unexpected package growth (pack sanity check, not loader budget): ${pack.unpackedSize} B`);
  } else {
    for (const field of ['dependencies', 'peerDependencies', 'optionalDependencies'])
      for (const [dep, range] of Object.entries(pkg[field] || {}))
        if (manifest.npm.some(e => e.name === dep)) assert.equal(range, `^${coreVersion}`, `${pkg.name} ${field}.${dep}`);
    if (entry.needsCore) assert.equal((pkg.dependencies || {})['nitro-xml'] ?? (pkg.peerDependencies || {})['nitro-xml'], `^${coreVersion}`, `${pkg.name} must depend on nitro-xml`);
    for (const [dep, range] of Object.entries(entry.peers || {})) assert.equal(pkg.peerDependencies[dep], range, `${pkg.name} peer ${dep}`);
    assert.ok(pack.unpackedSize < entry.maxUnpackedBytes, `Unexpected ${pkg.name} package growth`);
  }
  writeFileSync(`${out}/${dir}.json`, JSON.stringify(pack, null, 2) + '\n');
  console.log(`${pkg.name}: ${pack.size} B packed; ${pack.unpackedSize} B unpacked; ${files.size} files`);
  console.log([...files].join('\n'));
}
if (pending.length) {
  console.log(`pending packages: ${pending.join(', ')}`);
  assert.ok(!requireAll, `--require-all: not in the tree: ${pending.join(', ')}`);
}
