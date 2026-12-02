// SPDX-License-Identifier: MIT
import test from 'node:test';
import assert from 'node:assert/strict';
import { crateOf, report } from './wasm-size-report.mjs';

const u = (n) => [n]; // single-byte LEB (values < 128)
const section = (id, body) => [id, ...u(body.length), ...body];
const str = (s) => [...u(s.length), ...Buffer.from(s)];

function module(names, bodyLens, withNames = true) {
  const funcs = bodyLens.map((n) => [...u(n), ...new Array(n).fill(0x01)]).flat();
  const nameBody = [...str('name'), 1, ...u(1 + names.map((n) => 1 + 1 + n.length).reduce((a, b) => a + b, 0)),
    ...u(names.length), ...names.flatMap((n, i) => [i, ...str(n)])];
  return Buffer.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...section(3, [...u(names.length), ...names.map(() => 0)]),
    ...section(10, [...u(names.length), ...funcs]),
    ...(withNames ? section(0, nameBody) : [])]);
}

test('crateOf attributes legacy mangled names', () => {
  assert.equal(crateOf('_ZN14nitro_xml_docx5parse17h0123456789abcdefE'), 'nitro_xml_docx');
  assert.equal(crateOf('_ZN4core3fmt5write17hdeadbeefE'), 'core');
  assert.equal(crateOf('_ZN54_$LT$nitro_xml_xlsx..Cell$u20$as$u20$core..fmt..Debug$GT$3fmt17hE'), 'unattributed');
  assert.equal(crateOf('memcpy'), 'unattributed');
});

test('crateOf attributes v0 mangled names', () => {
  assert.equal(crateOf('_RNvNtCs1a2B_14nitro_xml_docx6layout6layout'), 'nitro_xml_docx');
  assert.equal(crateOf('_RNvCsgGDpGV2pB_4core3fmt'), 'core');
  assert.equal(crateOf('_RNvXs_C14nitro_xml_xlsxNtB4_4CellNtNtCs1_4core3fmt5Debug3fmt'), 'nitro_xml_xlsx');
});

test('report sums function bodies per crate', () => {
  const buf = module(['_ZN14nitro_xml_docx1a17hE', '_ZN14nitro_xml_docx1b17hE', '_ZN14nitro_xml_xlsx1c17hE'], [10, 20, 5]);
  const r = report(buf);
  assert.equal(r.namesPresent, true);
  assert.deepEqual(r.crates, [{ crate: 'nitro_xml_docx', bytes: 30 }, { crate: 'nitro_xml_xlsx', bytes: 5 }]);
  assert.equal(r.topFunctions[0].bytes, 20);
});

test('stripped binary falls back to unattributed', () => {
  const buf = module(['x'], [4], false);
  assert.equal(report(buf).crates[0].crate, 'unattributed');
});
