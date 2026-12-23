// SPDX-License-Identifier: MIT
// Catches: the edit-parity compare hiding a wrong shape name behind the one difference that is meant (#1466).
import { describe, expect, test } from 'bun:test';
import { withPowerPointNames } from './shape-names.mjs';

const sp = (id, name, prst) =>
	`<p:sp><p:nvSpPr><p:cNvPr id="${id}" name="${name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:prstGeom prst="${prst}"><a:avLst/></a:prstGeom></p:spPr></p:sp>`;
const slide = (...shapes) => `<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/></p:nvGrpSpPr>${shapes.join('')}</p:spTree>`;

describe("PowerPoint's names for new shapes in the pptx edit-parity compare", () => {
	test('an added ellipse is an Oval, and its neighbours keep their names', () => {
		const ref = slide(sp(7, 'Rectangle 7', 'rect'), sp(8, 'Rectangle 8', 'ellipse'), sp(9, 'Rectangle 9', 'rect'));
		expect(withPowerPointNames(ref)).toBe(slide(sp(7, 'Rectangle 7', 'rect'), sp(8, 'Oval 8', 'ellipse'), sp(9, 'Rectangle 9', 'rect')));
	});
	test('a name from the file is left alone', () => {
		const ref = slide(sp(8, 'Logo', 'ellipse'), sp(9, 'Rectangle 3', 'ellipse'), sp(10, 'Rectangle 10', 'star5'));
		expect(withPowerPointNames(ref)).toBe(ref);
	});
});
