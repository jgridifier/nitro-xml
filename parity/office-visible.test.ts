// SPDX-License-Identifier: MIT
// Catches: the docx oracle input fix (#1390) unwrapping too much (a smart tag inside a hyperlink,
// a content control in a table cell, which the Rust reader does not flatten either) or too little
// (leaving a smart tag, inline content control or block-level content control for the reference to drop).
import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';

const SCRIPT = join(import.meta.dir, 'oracle/office_visible_docx.py');
const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';

function unwrap(body: string): string {
	const xml = `<w:document xmlns:w="${W}"><w:body>${body}</w:body></w:document>`;
	const r = spawnSync('python3', ['-I', SCRIPT, '--xml'], { input: xml, encoding: 'utf8' });
	expect(r.status).toBe(0);
	return r.stdout.replace(/^.*<w:body>|<\/w:body>.*$/gs, '');
}

test('inline wrappers Word shows are unwrapped, their runs kept in place', () => {
	const out = unwrap(
		'<w:p><w:r><w:t>a</w:t></w:r><w:smartTag w:element="x"><w:smartTagPr><w:attr w:name="n" w:val="v"/></w:smartTagPr><w:r><w:t>b</w:t></w:r></w:smartTag>' +
			'<w:sdt><w:sdtPr><w:alias w:val="A"/></w:sdtPr><w:sdtContent><w:customXml w:element="c"><w:r><w:t>c</w:t></w:r></w:customXml></w:sdtContent></w:sdt></w:p>',
	);
	expect(out).toBe('<w:p><w:r><w:t>a</w:t></w:r><w:r><w:t>b</w:t></w:r><w:r><w:t>c</w:t></w:r></w:p>');
});

test('block-level content controls and custom XML are unwrapped to their paragraphs and tables', () => {
	const out = unwrap(
		'<w:p><w:r><w:t>a</w:t></w:r></w:p><w:sdt><w:sdtPr><w:alias w:val="A"/></w:sdtPr><w:sdtContent>' +
			'<w:customXml w:element="c"><w:customXmlPr/><w:p><w:r><w:t>b</w:t></w:r></w:p></w:customXml>' +
			'<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl></w:sdtContent><w:sdtEndPr/></w:sdt><w:sectPr/>',
	);
	expect(out).toBe(
		'<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r><w:t>b</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:sectPr/>',
	);
});

test('wrappers outside paragraph runs and story blocks are left alone (negative control)', () => {
	const inCell = '<w:tbl><w:tr><w:tc><w:sdt><w:sdtPr/><w:sdtContent><w:p><w:r><w:t>x</w:t></w:r></w:p></w:sdtContent></w:sdt></w:tc></w:tr></w:tbl>';
	expect(unwrap(inCell)).toBe(inCell);
	const inLink =
		'<w:p><w:hyperlink w:anchor="a"><w:smartTag w:element="x"><w:r><w:t>y</w:t></w:r></w:smartTag></w:hyperlink></w:p>';
	expect(unwrap(inLink)).toBe(inLink);
});
