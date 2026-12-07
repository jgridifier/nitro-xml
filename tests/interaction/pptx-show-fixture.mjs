// SPDX-License-Identifier: MIT
/**
 * Builds a deck with slide transitions and build animations for the Slide Show tests: the demo's
 * deck.pptx with `p:transition` / `p:timing` added to its slides (no binary fixture to maintain).
 *   slide 1  no transition; 3 build steps on the TextBox 2 (spid 3) and Rectangle 3 (spid 4):
 *            click: fade in spid 3, click: fly in spid 4, click: fade out spid 3
 *   slide 2  push (slow), advance on click
 *   slide 3  p14 vortex in mc:AlternateContent (p14:dur 700), advance after 1.2 s
 *   slide 4  fade
 *   slide 5  p14 honeycomb (no player yet: cross-fade and a debug note)
 */
import { readFileSync } from 'node:fs';
import { deflateRawSync } from 'node:zlib';
import { zipEntries } from './lib.mjs';

const CRC = Array.from({ length: 256 }, (_, n) => {
	let c = n;
	for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
	return c >>> 0;
});
const crc32 = (b) => {
	let c = 0xffffffff;
	for (const x of b) c = CRC[(c ^ x) & 0xff] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};

/** Zip `{name: Buffer}` (deflate). */
export function zip(files) {
	const parts = [];
	const central = [];
	let off = 0;
	for (const [name, data] of Object.entries(files)) {
		const nm = Buffer.from(name);
		const comp = deflateRawSync(data);
		const h = Buffer.alloc(30);
		h.writeUInt32LE(0x04034b50, 0);
		h.writeUInt16LE(20, 4);
		h.writeUInt16LE(8, 8);
		h.writeUInt32LE(crc32(data), 14);
		h.writeUInt32LE(comp.length, 18);
		h.writeUInt32LE(data.length, 22);
		h.writeUInt16LE(nm.length, 26);
		parts.push(h, nm, comp);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0);
		c.writeUInt16LE(20, 4);
		c.writeUInt16LE(20, 6);
		c.writeUInt16LE(8, 10);
		c.writeUInt32LE(crc32(data), 16);
		c.writeUInt32LE(comp.length, 20);
		c.writeUInt32LE(data.length, 24);
		c.writeUInt16LE(nm.length, 28);
		c.writeUInt32LE(off, 42);
		central.push(c, nm);
		off += 30 + nm.length + comp.length;
	}
	const cd = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(central.length / 2, 8);
	end.writeUInt16LE(central.length / 2, 10);
	end.writeUInt32LE(cd.length, 12);
	end.writeUInt32LE(off, 16);
	return Buffer.concat([...parts, cd, end]);
}

const eff = (id, spid, cls, preset, sub, node, filter, delay = 0) =>
	`<p:par><p:cTn id="${id}" presetID="${preset}" presetClass="${cls}" presetSubtype="${sub}" fill="hold" nodeType="${node}"><p:stCondLst><p:cond delay="${delay}"/></p:stCondLst><p:childTnLst>` +
	`<p:set><p:cBhvr><p:cTn id="${id + 1}" dur="1" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="${spid}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="${cls === 'exit' ? 'hidden' : 'visible'}"/></p:to></p:set>` +
	(!filter ? `<p:anim calcmode="lin" valueType="num"><p:cBhvr additive="base"><p:cTn id="${id + 2}" dur="500" fill="hold"/><p:tgtEl><p:spTgt spid="${spid}"/></p:tgtEl><p:attrNameLst><p:attrName>ppt_y</p:attrName></p:attrNameLst></p:cBhvr><p:tavLst><p:tav tm="0"><p:val><p:strVal val="1+#ppt_h/2"/></p:val></p:tav><p:tav tm="100000"><p:val><p:strVal val="#ppt_y"/></p:val></p:tav></p:tavLst></p:anim>` : '') +
	(filter ? `<p:animEffect transition="${cls === 'exit' ? 'out' : 'in'}" filter="${filter}"><p:cBhvr><p:cTn id="${id + 2}" dur="600"/><p:tgtEl><p:spTgt spid="${spid}"/></p:tgtEl></p:cBhvr></p:animEffect>` : '') +
	`</p:childTnLst></p:cTn></p:par>`;
const click = (id, inner) =>
	`<p:par><p:cTn id="${id}" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="${id + 1}" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>${inner}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>`;

export const TIMING =
	`<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>` +
	click(3, eff(5, 3, 'entr', 10, 0, 'clickEffect', 'fade')) +
	click(10, eff(12, 4, 'entr', 2, 4, 'clickEffect', '')) +
	click(20, eff(22, 3, 'exit', 10, 0, 'clickEffect', 'fade')) +
	`</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>`;

const ALT = (inner, fallback) =>
	`<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14">${inner}</mc:Choice><mc:Fallback>${fallback}</mc:Fallback></mc:AlternateContent>`;

export const TRANSITIONS = {
	2: '<p:transition spd="slow"><p:push dir="l"/></p:transition>',
	3: ALT('<p:transition spd="med" p14:dur="700" advTm="1200"><p14:vortex dir="r"/></p:transition>', '<p:transition spd="med" advTm="1200"><p:fade/></p:transition>'),
	4: '<p:transition spd="med"><p:fade/></p:transition>',
	5: ALT('<p:transition spd="med" p14:dur="600"><p14:honeycomb/></p:transition>', '<p:transition spd="med"><p:fade/></p:transition>'),
};

/** deck.pptx with the transitions and timing above; returns the bytes and the patched slide parts. */
export function buildShowDeck(src) {
	const z = zipEntries(readFileSync(src));
	const files = {};
	for (const [name, read] of Object.entries(z)) files[name] = read();
	for (let i = 1; i <= 5; i++) {
		const part = `ppt/slides/slide${i}.xml`;
		let xml = files[part].toString('utf8');
		const add = (TRANSITIONS[i] || '') + (i === 1 ? TIMING : '');
		xml = xml.replace('</p:clrMapOvr>', `</p:clrMapOvr>${add}`);
		files[part] = Buffer.from(xml);
	}
	return { bytes: zip(files), files };
}
