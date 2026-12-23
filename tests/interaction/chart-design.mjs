// SPDX-License-Identifier: MIT
/**
 * Chart Design in Excel and PowerPoint (Chromium): the tab comes and goes with the selected chart, its menus tick what
 * the chart has and change type, legend, labels, gridlines and titles, each one undo step in the saved chart part.
 * Run: node tests/interaction/chart-design.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const server = await startServer();
const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
// Wait for the state the next assertion reads, never a fixed sleep.
const until = async (fn, ms = 10_000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await new Promise((r) => setTimeout(r, 25));
	}
	return false;
};

const APPS = {
	xlsx: {
		page: 'xlsx-full.html',
		ready: (el) => el.document && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.chrome')?.getBoundingClientRect().height > 0,
		insert: async (run) => {
			await run((el) => el.shellAction('select', 'A1:D6'));
			await run((el) => el.shellAction('cmd', 'insert.chart=column-stacked'));
		},
		// Any cell takes the selection off the chart.
		leave: (run) => run((el) => el.shellAction('select', 'A1')),
	},
	pptx: {
		page: 'pptx-full.html',
		ready: (el) => el.readonly === false && el.document && el.shadowRoot.querySelector('[aria-roledescription=slide] .pptxv-para span'),
		insert: (run) => run((el) => el.shellAction('cmd', 'insert.chart=column-stacked')),
		leave: async (run, page) => {
			await run((el) => el._v.focus());
			await page.keyboard.press('Escape');
		},
	},
};

for (const [format, app] of Object.entries(APPS)) {
	const check = (ok, msg) => ok || failures.push(`${format}: ${msg}`);
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.setDefaultTimeout(20_000);
	try {
		await page.goto(`${server.url}/${app.page}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(`(() => { const el = document.querySelector('nitro-${format}'); return el && el.shadowRoot && (${app.ready})(el); })()`, null, { timeout: 60_000 });
		const run = (fn) => page.evaluate(`(async () => { await (${fn})(document.querySelector('nitro-${format}')); })()`);
		const parts = () =>
			page.evaluate(async (f) => Array.from(await document.querySelector(`nitro-${f}`).save()), format).then((bytes) => {
				const z = zipEntries(Buffer.from(bytes));
				return Object.fromEntries(Object.keys(z).filter((n) => /charts\/chart\d+\.xml$/.test(n)).map((n) => [n, z[n]().toString('utf8')]));
			});
		const before = Object.keys(await parts());
		/** The inserted chart's saved part, once `pred` holds for it. */
		const saved = async (label, pred) => {
			let xml = '';
			const ok = await until(async () => {
				const all = await parts();
				xml = all[Object.keys(all).find((n) => !before.includes(n))] || '';
				return xml && pred(xml);
			});
			check(ok, `${label}: ${xml ? xml.slice(0, 1500) : 'no new chart part'}`);
		};
		const tab = page.getByRole('tab', { name: 'Chart Design', exact: true });
		const menu = async (button, item) => {
			await page.locator('.ox .rbn').getByRole('button', { name: button }).first().click();
			const entry = page.locator('.ox .dm').getByRole('menuitemradio', { name: item, exact: true });
			await entry.waitFor();
			return entry;
		};

		// Catches: a tab that never shows, or shows with nothing selected.
		check((await tab.count()) === 0, 'Chart Design shows with no chart selected');
		await app.insert(run);
		await tab.click();
		await saved('stacked columns', (x) => x.includes('<c:grouping val="stacked"/>') && x.includes('<c:overlap val="100"/>'));
		// PowerPoint's new charts have their legend at the bottom, Excel's have none.
		const legend = (x) => /<c:legendPos val="(\w+)"/.exec(x)?.[1];
		let first;
		await saved('the new chart', (x) => ((first = legend(x)), true));

		// Catches: a menu that ticks nothing, or the wrong type.
		const line = await menu(/Change Chart Type/, 'Line');
		const stacked = page.locator('.ox .dm [data-testid="ribbon-command-chart.type=column-stacked"]');
		check(await until(async () => (await stacked.getAttribute('aria-checked')) === 'true'), 'Change Chart Type does not tick Stacked Column');
		check((await line.getAttribute('aria-checked')) === 'false', 'Change Chart Type ticks Line on a column chart');
		await line.click();
		await saved('line', (x) => x.includes('<c:lineChart>') && !x.includes('<c:barChart>'));

		// Catches: a type change that takes the tab away, and legend or label picks that miss the file.
		await (await menu(/^Legend/, 'Bottom')).click();
		await saved('legend', (x) => x.includes('<c:legendPos val="b"/>'));
		const percent = await menu(/^Data Labels/, 'Percentages');
		check(await until(() => percent.isDisabled()), 'Percentages is offered on a line chart');
		await page.locator('.ox .dm').getByRole('menuitemradio', { name: 'Values', exact: true }).click();
		await saved('labels', (x) => x.includes('<c:showVal val="1"/>'));
		await (await menu(/^Gridlines/, 'Hide Gridlines')).click();
		await saved('gridlines', (x) => !x.includes('<c:majorGridlines'));

		// Catches: a titles dialog that opens empty, drops a title or doesn't close.
		await page.locator('.ox .rbn').getByRole('button', { name: /^Chart Titles/ }).click();
		const dialog = page.locator('[data-testid="chart-titles-dialog"]');
		await dialog.locator('[data-testid="cl-title"]').fill('Revenue & costs');
		await dialog.locator('[data-testid="cl-valueTitle"]').fill('$m');
		await page.keyboard.press('Enter');
		await dialog.waitFor({ state: 'detached' });
		await saved('titles', (x) => x.includes('Revenue &amp; costs') && x.includes('$m'));
		await page.locator('.ox .rbn').getByRole('button', { name: /^Chart Titles/ }).click();
		check((await dialog.locator('[data-testid="cl-title"]').inputValue()) === 'Revenue & costs', 'the titles dialog does not open with the title the chart has');
		await page.keyboard.press('Escape');
		await dialog.waitFor({ state: 'detached' });

		if (format === 'pptx') {
			// Catches: a Switch Row/Column that changes nothing in PowerPoint, or can't be pressed back.
			const series = (x) => x.split('<c:ser>').length - 1;
			const turn = page.locator('.ox .rbn').getByRole('button', { name: /^Switch Row/ });
			await saved('before the switch', (x) => series(x) === 3);
			await turn.click();
			await saved('switched', (x) => series(x) === 4);
			await turn.click();
			await saved('switched back', (x) => series(x) === 3);
			for (let i = 0; i < 2; i++) await run((el) => el.shellAction('cmd', 'edit.undo'));
		}
		if (format === 'xlsx') {
			// Catches: Select Data closing on a refused range, or a good one not reaching the chart.
			await page.locator('.ox .rbn').getByRole('button', { name: /^Select Data/ }).click();
			const range = page.locator('[data-testid="chart-range-dialog"]');
			await range.locator('[data-testid="cl-range"]').fill('nope');
			await page.keyboard.press('Enter');
			check(await until(async () => (await range.locator('[data-e]').textContent()).includes('nope')), 'a refused range says nothing in the dialog');
			await range.locator('[data-testid="cl-range"]').fill('A1:C6');
			await page.keyboard.press('Enter');
			await range.waitFor({ state: 'detached' });
			await saved('range', (x) => !x.includes('$D$'));
			await run((el) => el.shellAction('cmd', 'edit.undo'));
			// Catches: Switch Row/Column that does nothing, or that a second press doesn't take back.
			const inRows = (x) => {
				const f = /<c:val><c:numRef><c:f>[^<]*\$[A-Z]+\$(\d+):\$[A-Z]+\$(\d+)</.exec(x);
				return f && f[1] === f[2];
			};
			const turn = page.locator('.ox .rbn').getByRole('button', { name: /^Switch Row\/Column/ });
			await turn.click();
			await saved('switched', (x) => inRows(x));
			await turn.click();
			await saved('switched back', (x) => !inRows(x));
			for (let i = 0; i < 2; i++) await run((el) => el.shellAction('cmd', 'edit.undo'));
		}

		// Catches: a Chart Design step that takes more than one undo. Titles, gridlines, labels, legend, type.
		for (let i = 0; i < 5; i++) await run((el) => el.shellAction('cmd', 'edit.undo'));
		await saved('undo', (x) => x.includes('<c:grouping val="stacked"/>') && legend(x) === first && !x.includes('Revenue &amp; costs'));

		// Catches: the tab staying behind after the selection leaves the chart.
		await app.leave(run, page);
		check(await until(async () => (await tab.count()) === 0), 'Chart Design stays after the chart is deselected');
	} catch (e) {
		failures.push(`${format}: ${String(e && e.stack ? e.stack : e)}`);
	}
	await page.close();
}
await browser.close();
server.close();
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'chart design: ok');
process.exit(failures.length ? 1 : 0);
