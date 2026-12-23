// SPDX-License-Identifier: MIT
// The names PowerPoint gives new shapes. Upstream calls every shape it adds "Rectangle N"; the Rust writer names it after
// its kind, as PowerPoint does (#1466: the Selection Pane lists shapes by these names). Only such a name is put right in
// the expected slide, which is then compared whole (no slide-wide waiver).

/** Kinds the edit scripts add, and PowerPoint's name for each; a rectangle keeps the one it has. */
const KINDS = { ellipse: 'Oval' };

/**
 * `xml` with the shapes that upstream named "Rectangle <their id>" called what PowerPoint calls their kind.
 * @param {string} xml a slide as the reference saved it
 */
export function withPowerPointNames(xml) {
	return xml.replace(/<((?:\w+:)?)sp[\s>][\s\S]*?<\/\1sp>/g, (shape) => {
		const kind = KINDS[/<(?:\w+:)?prstGeom\b[^>]*?\bprst="(\w+)"/.exec(shape)?.[1]];
		if (!kind) return shape;
		return shape.replace(/<(?:\w+:)?cNvPr\b[^>]*>/, (tag) => {
			const id = /\bid="(\d+)"/.exec(tag)?.[1];
			return tag.replace(`name="Rectangle ${id}"`, `name="${kind} ${id}"`);
		});
	});
}
