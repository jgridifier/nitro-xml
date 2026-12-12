// SPDX-License-Identifier: MIT
// Catches: the edit-parity compare hiding a real document.xml change, or a changed existing Word paragraph id, behind the paraId allowance (#698).
import { describe, expect, test } from 'bun:test';
import { onlyAddsParaIds, withoutParaIds } from './persistence.mjs';

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const W14 = 'http://schemas.microsoft.com/office/word/2010/wordml';
const MC = 'http://schemas.openxmlformats.org/markup-compatibility/2006';
const doc = (rootAttrs, paras) =>
	`<{${W}}document${rootAttrs}><{${W}}body>${paras.join('')}</{${W}}body></{${W}}document>`;
const p = (attrs, text) => `<{${W}}p${attrs}><{${W}}r><{${W}}t>"${text}"</{${W}}t></{${W}}r></{${W}}p>`;
const id = (v) => ` {${W14}}paraId="${v}"`;

describe('paraId allowance in the docx edit-parity compare', () => {
	test('added ids and the w14 Ignorable token are allowed', () => {
		const ref = doc('', [p('', 'a'), p('', 'b')]);
		const out = doc(` {${MC}}Ignorable="w14"`, [p(id('1A2B3C4D'), 'a'), p(id('0000BEEF'), 'b')]);
		expect(onlyAddsParaIds(ref, out)).toBe(true);
	});
	test('other Ignorable tokens must still match', () => {
		const ref = doc(` {${MC}}Ignorable="w15"`, [p('', 'a')]);
		expect(onlyAddsParaIds(ref, doc(` {${MC}}Ignorable="w14 w15"`, [p('', 'a')]))).toBe(true);
		expect(onlyAddsParaIds(ref, doc('', [p('', 'a')]))).toBe(false);
	});
	test('a text change is not hidden', () => {
		const ref = doc('', [p('', 'a')]);
		expect(onlyAddsParaIds(ref, doc('', [p(id('1A2B3C4D'), 'x')]))).toBe(false);
	});
	test('a changed existing id fails', () => {
		const ref = doc('', [p(id('11111111'), 'a')]);
		expect(onlyAddsParaIds(ref, doc('', [p(id('11111111'), 'a')]))).toBe(true);
		expect(onlyAddsParaIds(ref, doc('', [p(id('22222222'), 'a')]))).toBe(false);
		expect(onlyAddsParaIds(ref, doc('', [p('', 'a')]))).toBe(false);
	});
	test('withoutParaIds drops the Ignorable attribute when w14 was its only token', () => {
		expect(withoutParaIds(doc(` {${MC}}Ignorable="w14"`, []))).toBe(doc('', []));
	});
});
