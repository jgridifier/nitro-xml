// SPDX-License-Identifier: MIT
/**
 * PowerPoint Insert > Picture, pasted images and dropped image files on the built pptx-full demo (Chromium), #1212;
 * and the table demo action / typing on a table, #1211 slice 1.
 * Run: node tests/interaction/pptx-insert-picture.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { deflateSync } from 'node:zlib';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-insert-picture-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const EMU = 9525; // one slide px

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
const server = createServer((req, rsp) => {
	const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
	try {
		if (!f.startsWith(SITE) || !statSync(f).isFile()) throw new Error('404');
		rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
		createReadStream(f).pipe(rsp);
	} catch {
		rsp.writeHead(404).end();
	}
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
// Wait for the state the next assertion reads (never a fixed sleep); on timeout the assertion reports the actual state.
const until = async (fn, ms = 10_000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await new Promise((r) => setTimeout(r, 25));
	}
	return false;
};

const CRC = Array.from({ length: 256 }, (_, n) => {
	let c = n;
	for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
	return c >>> 0;
});
const crc32 = (b) => {
	let c = 0xffffffff;
	for (const x of b) c = CRC[(c ^ x) & 255] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};
/** A real w x h RGB PNG (decodable by the browser). */
const makePng = (w, h) => {
	const chunk = (type, data) => {
		const body = Buffer.concat([Buffer.from(type), data]);
		const out = Buffer.alloc(12 + data.length);
		out.writeUInt32BE(data.length, 0);
		body.copy(out, 4);
		out.writeUInt32BE(crc32(body), 8 + data.length);
		return out;
	};
	const ihdr = Buffer.alloc(13);
	ihdr.writeUInt32BE(w, 0);
	ihdr.writeUInt32BE(h, 4);
	ihdr.set([8, 2, 0, 0, 0], 8);
	const raw = Buffer.alloc((w * 3 + 1) * h, 0x80);
	for (let y = 0; y < h; y++) raw[y * (w * 3 + 1)] = 0;
	return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
};

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	const pageErrors = [];
	page.on('pageerror', (e) => pageErrors.push(String(e)));
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await until(() => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]').length >= 1));
	const errors = [];
	await page.exposeFunction('__nxErr', (m) => errors.push(m));
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__nxErr(String((e.detail && e.detail.message) || e.detail))));

	const stage = () =>
		page.evaluate(() => {
			const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]');
			const r = s.getBoundingClientRect();
			return { x: r.x, y: r.y, w: s.offsetWidth, h: s.offsetHeight, k: r.width / s.offsetWidth };
		});
	const saved = async () => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
	const slideXml = async () => (await saved())['ppt/slides/slide1.xml']().toString('utf8');
	/** Every p:pic of the saved slide: its media target and box in slide px. */
	const pics = async () => {
		const z = await saved();
		const xml = z['ppt/slides/slide1.xml']().toString('utf8');
		const rels = z['ppt/slides/_rels/slide1.xml.rels']().toString('utf8');
		return xml.split('<p:pic>').slice(1).map((p) => {
			const rid = /r:embed="([^"]+)"/.exec(p)?.[1];
			const m = /<a:off x="(-?\d+)" y="(-?\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"/.exec(p);
			const target = new RegExp(`<Relationship [^>]*Id="${rid}"[^>]*>`).exec(rels)?.[0] || '';
			const [x, y, w, h] = m ? m.slice(1).map((v) => +v / EMU) : [NaN, NaN, NaN, NaN];
			return { rid, x, y, w, h, target: /Target="([^"]+)"/.exec(target)?.[1], relType: /Type="([^"]+)"/.exec(target)?.[1] };
		});
	};
	const picCount = async () => (await pics()).length;
	const near = (a, b, tol = 1.5) => Math.abs(a - b) <= tol;
	const selection = () => page.evaluate(() => document.querySelector('nitro-pptx').getSelection());
	const barrier = () => page.evaluate(() => document.querySelector('nitro-pptx').getContent());
	const before = await picCount();
	const S = await stage();

	// ---- #1211: the Cell Text demo action is gone from the Insert ribbon ----
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	const pictureBtn = page.getByRole('button', { name: 'Insert a picture' });
	// Catches: the Cell Text demo action (it overwrites cell A1 with "Nitro cell") staying in the Insert ribbon.
	check((await page.getByRole('button', { name: /Cell Text|Set cell text/ }).count()) === 0, 'Insert > Cell Text is still in the ribbon');
	// Catches: the table.cell-text command staying bound to a hidden ribbon button.
	check((await page.locator('[data-testid="ribbon-command-table.cell-text"]').count()) === 0, 'the table.cell-text command is still bound to a ribbon button');

	// ---- Insert > Picture opens a file picker and inserts the chosen file at its natural size, centred ----
	const [chooser] = await Promise.all([page.waitForEvent('filechooser'), pictureBtn.click()]);
	const accept = await chooser.element().getAttribute('accept');
	// Catches: the picker offering every file type, or missing a format PowerPoint inserts (png, jpeg, gif, bmp).
	check(/image\/png/.test(accept || '') && /image\/jpeg/.test(accept || '') && /image\/gif/.test(accept || '') && /image\/bmp/.test(accept || ''), `file picker accept was ${accept}`);
	await chooser.setFiles({ name: 'wide.png', mimeType: 'image/png', buffer: makePng(400, 200) });
	// Catches: Insert > Picture still inserting a hard-coded 1x1 PNG, or ignoring the chosen file.
	check(await until(async () => (await picCount()) === before + 1), 'Insert > Picture with a chosen file did not add a picture');
	let all = await pics();
	let p = all[all.length - 1] || {};
	// Catches: the picture not taking the image's natural size (96 dpi) from its header.
	check(near(p.w, 400) && near(p.h, 200), `a 400x200 picture was not inserted at its natural size: ${p.w}x${p.h}`);
	// Catches: the picture landing at a fixed corner position instead of the slide centre.
	check(near(p.x, (S.w - 400) / 2) && near(p.y, (S.h - 200) / 2), `picture is not centred on the slide: ${p.x},${p.y}`);
	// Catches: the saved slide relating to the media part with a wrong path or name (not ppt/media/imageN.png).
	check(/^\.\.\/media\/image\d+\.png$/.test(p.target || ''), `picture relationship target was ${p.target}`);
	// Catches: the slide relationship of the picture having a non-image type.
	check(/\/relationships\/image$/.test(p.relType || ''), `picture relationship type was ${p.relType}`);
	let z = await saved();
	const media = (p.target || '').replace('..', 'ppt');
	// Catches: the media bytes missing from the saved package.
	check(!!z[media], `media part ${media} is not in the package`);
	const types = z['[Content_Types].xml']().toString('utf8');
	// Catches: a saved picture whose extension has no content type (PowerPoint asks to repair).
	check(/<Default Extension="png" ContentType="image\/png"\/>/.test(types), 'no Default content type for png');
	// Catches: an Override per image where the extension Default is what PowerPoint writes.
	check(!types.includes(`/${media}"`), 'the media part got its own Override instead of the png Default');
	await until(async () => !!(await selection()).shapeId);
	const sel = await selection();
	// Catches: the inserted picture not being the selection (no handles, the next key acts on something else).
	check(/-pic-/.test(sel.shapeId || '') && /^Picture/.test(sel.shapeName || ''), `the inserted picture is not the selection: ${JSON.stringify(sel)}`);

	// A photo bigger than the slide is scaled down to fit, same aspect, centred.
	const [chooser2] = await Promise.all([page.waitForEvent('filechooser'), pictureBtn.click()]);
	await chooser2.setFiles({ name: 'huge.png', mimeType: 'image/png', buffer: makePng(3000, 1500) });
	// Catches: a large photo failing to insert (the bytes crossing the worker, base64 size limits).
	check(await until(async () => (await picCount()) === before + 2, 30_000), 'a large picture was not inserted');
	all = await pics();
	p = all[all.length - 1] || {};
	// Catches: scale-to-fit using a different factor per axis, distorting the picture.
	check(near(p.w / p.h, 2, 0.01), `scaled picture changed aspect: ${p.w}x${p.h}`);
	// Catches: a large picture overflowing the slide, or shrunk further than needed.
	check(p.w <= S.w + 0.5 && p.h <= S.h + 0.5 && (near(p.w, S.w) || near(p.h, S.h)), `scaled picture does not fill the slide on one axis: ${p.w}x${p.h} on ${S.w}x${S.h}`);
	// Catches: the scaled picture not being centred.
	check(near(p.x, (S.w - p.w) / 2) && near(p.y, (S.h - p.h) / 2), `scaled picture is not centred: ${p.x},${p.y}`);

	// One Ctrl+Z removes the whole insert, the media part with it.
	await page.keyboard.press('Control+z');
	// Catches: an insert taking more than one undo step, or Ctrl+Z not undoing it.
	check(await until(async () => (await picCount()) === before + 1), 'Ctrl+Z did not remove the large picture in one step');
	// Catches: undo of the second picture also removing the first.
	check(!!(await saved())[media], 'Ctrl+Z of the second picture also removed the first');
	await page.keyboard.press('Control+z');
	// Catches: the first picture surviving its own undo.
	check(await until(async () => (await picCount()) === before), 'Ctrl+Z did not remove the first picture');
	z = await saved();
	// Catches: undo leaving the image bytes in the saved package.
	check(!z[media], 'Ctrl+Z left the media part in the package');

	// ---- Refusals are errors on the element, with a reason; the deck is untouched ----
	for (const [file, code] of [
		[{ name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('not a picture') }, 'picture_unsupported'],
		[{ name: 'cut.png', mimeType: 'image/png', buffer: makePng(40, 40).subarray(0, 20) }, 'picture_corrupt'],
	]) {
		const n = errors.length;
		const [c] = await Promise.all([page.waitForEvent('filechooser'), pictureBtn.click()]);
		await c.setFiles(file);
		// Catches: a non-image or corrupt image being dropped silently with no error to the host.
		check(await until(() => errors.length > n), `${file.name} was dropped without an error`);
		// Catches: a refusal with no reason, or the wrong reason, for the file.
		check((errors[n] || '').includes(code), `${file.name} was refused with "${errors[n]}", expected ${code}`);
		// Catches: a refused file still changing the deck.
		check((await picCount()) === before, `${file.name} changed the deck`);
	}

	// ---- An SVG file is a picture (#1423): inserted like any other, one Ctrl+Z removes it ----
	{
		const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="#c00"/></svg>';
		const [c] = await Promise.all([page.waitForEvent('filechooser'), pictureBtn.click()]);
		await c.setFiles({ name: 'logo.svg', mimeType: 'image/svg+xml', buffer: Buffer.from(svg) });
		// Catches: an SVG file refused, or inserting nothing, now that the deck can hold SVG pictures.
		check(await until(async () => (await picCount()) === before + 1), 'an SVG file was not inserted as a picture');
		await page.keyboard.press('Control+z');
		// Catches: an SVG insert taking more than one undo step.
		check(await until(async () => (await picCount()) === before), 'Ctrl+Z did not remove the SVG picture');
	}

	// ---- Ctrl+V of an image on the slide (no text being edited) ----
	await page.mouse.click(S.x + S.w * S.k * 0.03, S.y + S.h * S.k * 0.93);
	// Catches: a stale selection making the paste act on a shape instead of the slide.
	check(await until(async () => !(await selection()).shapeId), 'the empty-slide click left a selection');
	const pasteImage = (b64, name, type, text) =>
		page.evaluate(
			([b64, name, type, text]) => {
				let a = document.activeElement;
				while (a && a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
				const dt = new DataTransfer();
				if (b64) dt.items.add(new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], name, { type }));
				if (text) dt.setData('text/plain', text);
				const ev = new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true, composed: true });
				a.dispatchEvent(ev);
				return { tag: a.tagName, prevented: ev.defaultPrevented };
			},
			[b64, name, type, text],
		);
	const pasted = await pasteImage(makePng(300, 120).toString('base64'), 'clip.png', 'image/png', '');
	// Catches: the paste event of an image falling through to the browser default (nothing happens, or the image is pasted as text).
	check(pasted.prevented, `the focused ${pasted.tag} ignored the pasted image`);
	// Catches: Ctrl+V of an image from the clipboard inserting nothing.
	check(await until(async () => (await picCount()) === before + 1), 'Ctrl+V of an image did not insert a picture');
	p = (await pics()).pop() || {};
	// Catches: a pasted picture not at natural size and centred.
	check(near(p.w, 300) && near(p.h, 120) && near(p.x, (S.w - 300) / 2), `pasted picture box was ${p.x},${p.y} ${p.w}x${p.h}`);
	// Catches: the pasted picture not being selected.
	check(await until(async () => !!(await selection()).shapeId), 'the pasted picture is not selected');
	await page.keyboard.press('Control+z');
	// Catches: a paste taking more than one undo step.
	check(await until(async () => (await picCount()) === before), 'Ctrl+Z did not remove the pasted picture');

	// Text only on the clipboard still pastes as a text box (the image path does not swallow it).
	await page.mouse.click(S.x + S.w * S.k * 0.03, S.y + S.h * S.k * 0.93);
	// Catches: a stale selection before the text paste.
	check(await until(async () => !(await selection()).shapeId), 'the empty-slide click left a selection (2)');
	const shapesBefore = (await barrier()).slides[0].shapes.length;
	await pasteImage('', '', '', 'Plain pasted words');
	// Catches: the image paste path swallowing a text-only paste.
	check(await until(async () => (await barrier()).slides[0].shapes.length === shapesBefore + 1), 'text-only paste no longer makes a text box');
	// Catches: the pasted text box being created empty.
	check((await slideXml()).includes('Plain pasted words'), 'text-only paste did not reach the slide');
	await page.keyboard.press('Control+z');
	// Catches: the text paste taking more than one undo step.
	check(await until(async () => (await barrier()).slides[0].shapes.length === shapesBefore), 'Ctrl+Z did not remove the pasted text box');

	// ---- Dropping an image file inserts it at the drop point; other drags are left alone ----
	const drop = (b64, fx, fy, withFile = true) =>
		page.evaluate(
			([b64, fx, fy, withFile]) => {
				const sr = document.querySelector('nitro-pptx').shadowRoot;
				const s = sr.querySelector('[aria-roledescription=slide]');
				const r = s.getBoundingClientRect();
				const dt = new DataTransfer();
				if (withFile) dt.items.add(new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], 'dropped.png', { type: 'image/png' }));
				else dt.setData('text/plain', 'just text');
				const at = { clientX: r.x + r.width * fx, clientY: r.y + r.height * fy, bubbles: true, cancelable: true, composed: true, dataTransfer: dt };
				const over = new DragEvent('dragover', at);
				s.dispatchEvent(over);
				const dropped = new DragEvent('drop', at);
				s.dispatchEvent(dropped);
				return { overPrevented: over.defaultPrevented, dropPrevented: dropped.defaultPrevented };
			},
			[b64, fx, fy, withFile],
		);
	const textDrag = await drop('', 0.5, 0.5, false);
	// Catches: the drop handler taking text or shape drags (it must only take files).
	check(!textDrag.overPrevented && !textDrag.dropPrevented, 'a text drag over the slide was taken as a picture drop');
	const png = makePng(200, 100).toString('base64');
	const dropped = await drop(png, 0.25, 0.3);
	// Catches: a dropped file not being cancelled, so the browser navigates away to the image.
	check(dropped.dropPrevented, 'the browser would navigate to a dropped file');
	// Catches: dropping an image file on the slide inserting nothing.
	check(await until(async () => (await picCount()) === before + 1), 'dropping an image file did not insert a picture');
	p = (await pics()).pop() || {};
	// Catches: the dropped picture landing at the slide centre instead of the drop point.
	check(near(p.x + p.w / 2, S.w * 0.25) && near(p.y + p.h / 2, S.h * 0.3), `dropped picture is centred at ${p.x + p.w / 2},${p.y + p.h / 2}, not on the drop point ${S.w * 0.25},${S.h * 0.3}`);
	// Catches: the dropped picture not being selected.
	check(await until(async () => !!(await selection()).shapeId), 'the dropped picture is not selected');

	// ---- Crop: the handles trim the picture, the image moves behind the frame, each drag is one undo step ----
	const drag = async (id, dx, dy) => {
		const b = await page.getByTestId(id).boundingBox();
		const [x, y] = [b.x + b.width / 2, b.y + b.height / 2];
		await page.mouse.move(x, y);
		await page.mouse.down();
		await page.mouse.move(x + (dx * S.k) / 2, y + (dy * S.k) / 2);
		await page.mouse.move(x + dx * S.k, y + dy * S.k);
		await page.mouse.up();
	};
	/** The dropped picture's box and its crop in percent, as saved. */
	const cropped = async () => {
		const xml = (await slideXml()).split('<p:pic>').pop().split('</p:pic>')[0];
		const rect = /<a:srcRect([^>]*)>/.exec(xml)?.[1] || '';
		const side = (s) => +(new RegExp(`\\b${s}="(\\d+)"`).exec(rect)?.[1] || 0) / 1000;
		return { ...((await pics()).pop() || {}), l: side('l'), t: side('t'), r: side('r'), b: side('b') };
	};
	const became = async (want, what) => {
		let got = {};
		const same = await until(async () => ((got = await cropped()), Object.entries(want).every(([k, v]) => typeof v !== 'number' || near(got[k], v))));
		check(same, `${what}: ${JSON.stringify(got)}, not ${JSON.stringify(want)}`);
	};
	const whole = await cropped();
	await page.getByRole('tab', { name: 'Picture Format', exact: true }).click();
	// The toolbar over the slide has a Crop of its own.
	await page.locator('.ox .rbn [data-testid="ribbon-command-picture.crop"]').click();
	// Catches: the Crop button only opening the list of shapes, with no handles to drag.
	check(await until(async () => page.getByTestId('crop-l').isVisible()), 'Crop shows no handles');
	await drag('crop-l', 50, 0);
	// Catches: a dragged edge stretching or moving the image instead of trimming it.
	await became({ x: whole.x + 50, y: whole.y, w: 150, h: 100, l: 25, r: 0 }, 'the left edge dragged in');
	await drag('crop-frame', 20, 0);
	// Catches: dragging the image while cropping moving the picture on the slide.
	await became({ x: whole.x + 50, y: whole.y, w: 150, h: 100, l: 15, r: 10 }, 'the image dragged behind its frame');
	await page.getByTestId('crop-b').focus();
	for (let i = 0; i < 5; i++) await page.keyboard.press('ArrowUp');
	// Catches: a crop that only the mouse can make.
	await became({ h: 95, b: 5 }, 'the bottom edge moved by keys');
	await page.keyboard.press('Control+z');
	// Catches: Ctrl+Z going nowhere while the handles have the focus, or a run of arrow keys taking an undo step each.
	await became({ h: 100, b: 0, l: 15 }, 'Undo while cropping');
	await page.keyboard.press('Escape');
	// Catches: handles that stay after Escape.
	check(await until(async () => (await page.getByTestId('crop').count()) === 0), 'Escape leaves the crop handles');
	await page.keyboard.press('Control+z');
	await page.keyboard.press('Control+z');
	await became({ ...whole }, 'Undo after cropping');
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();

	// A drop on the very corner is clamped onto the slide.
	await drop(png, 0.995, 0.995);
	// Catches: a drop near the slide edge being refused.
	check(await until(async () => (await picCount()) === before + 2), 'the corner drop did not insert a picture');
	p = (await pics()).pop() || {};
	// Catches: a corner drop leaving the picture partly off the slide.
	check(near(p.x + p.w, S.w, 0.5) && near(p.y + p.h, S.h, 0.5), `corner drop left the slide: ${p.x},${p.y} ${p.w}x${p.h}`);
	await page.keyboard.press('Control+z');
	await page.keyboard.press('Control+z');
	// Catches: a drop taking more than one undo step.
	check(await until(async () => (await picCount()) === before), 'Ctrl+Z did not remove the dropped pictures');
	// Catches: a successful insert, paste or drop also raising an error event.
	check(errors.length === 2, `unexpected error events: ${errors.slice(2)}`);

	// ---- #1211: typing, Esc, F2 and a double-click on a new table edit a cell without errors ----
	// Insert > Table opens the columns x rows grid; the 2 x 2 block inserts the table the ribbon button used to insert.
	await page.getByRole('button', { name: 'Insert a table' }).click();
	await page.locator('[data-testid="table-picker-cell-2x2"]').click();
	// Catches: Insert > Table not adding the table the next checks type on.
	check(await until(async () => (await slideXml()).includes('<a:tbl>')), 'Insert > Table did not add a table');
	// Catches: the inserted table not being the selection.
	check(await until(async () => !!(await selection()).shapeId), 'the inserted table is not selected');
	const table = (await selection()).shapeId;
	const errsBefore = errors.length;
	const firstCell = async () => {
		const xml = await slideXml();
		return [.../<a:tc\b.*?<\/a:tc>/s.exec(xml)[0].matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('');
	};
	await page.keyboard.type('abc');
	// Catches: a new table not taking the caret in its first cell, so what is typed next is lost.
	check(await until(async () => (await firstCell()) === 'abc'), `typing after Insert > Table gave the first cell ${JSON.stringify(await firstCell())}`);
	// Esc leaves the cell: the table is selected as a whole and typing edits nothing.
	await page.keyboard.press('Escape');
	await page.keyboard.type('xy');
	await barrier();
	check((await firstCell()) === 'abc', `typing on a table with no cell picked gave the first cell ${JSON.stringify(await firstCell())}`);
	// F2 goes back to the cell, the caret at the end of its text.
	await page.keyboard.press('F2');
	await page.keyboard.press('Backspace');
	check(await until(async () => (await firstCell()) === 'ab'), `F2 and Backspace gave the first cell ${JSON.stringify(await firstCell())}`);
	const box = await page.evaluate((id) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const r = sr.querySelector(`[data-element-id="${id}"]`).getBoundingClientRect();
		// A point where the table itself is the topmost shape (the inserted table overlaps the title).
		for (let fy = 0.1; fy < 1; fy += 0.1) {
			for (let fx = 0.1; fx < 1; fx += 0.1) {
				const x = r.x + r.width * fx;
				const y = r.y + r.height * fy;
				const hit = sr.elementFromPoint(x, y);
				if (hit && hit.closest('[data-element-id]')?.getAttribute('data-element-id') === id) return { x, y };
			}
		}
		return null;
	}, table);
	check(!!box, 'no point of the table is clickable');
	await page.mouse.dblclick(box.x, box.y);
	await page.keyboard.type('z');
	// The key reaches the engine through a queue: wait for the cell to hold it.
	const cellEdited = async () => {
		const xmlAfter = await slideXml();
		return /<a:t>[^<]*z[^<]*<\/a:t>/.test(xmlAfter.slice(xmlAfter.indexOf('<a:tbl>')));
	};
	const edited = await until(cellEdited);
	// Catches: typing, F2 or a double-click on a table throwing an uncaught page error (rolled back setShapeText: text_body_missing).
	check(pageErrors.length === 0, `typing on a table threw an uncaught page error: ${pageErrors}`);
	// Catches: a cell edit surfacing as an error event.
	check(errors.length === errsBefore, `typing on a table raised error events: ${errors.slice(errsBefore)}`);
	// Catches: typing on a table not reaching a cell (it is a cell now, not a stray text body).
	check(edited, 'typing in a clicked cell of the table did not edit it');
	// Catches: the cell edit dropping the table selection.
	check((await selection()).shapeId === table, `the table lost its selection: ${JSON.stringify(await selection())}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx insert picture:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx insert picture: picker, paste and drop insert at natural size, refusals report, undo is one step, typing on a table edits a cell cleanly');
