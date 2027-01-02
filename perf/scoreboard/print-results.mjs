// SPDX-License-Identifier: MIT
// Carries race result files through a CI log (the scoreboard job uploads nothing).
//   node print-results.mjs <result.json>...            prints each file as gzip + base64 between two marker lines
//   node print-results.mjs --read <job.log> <out-dir>  writes the files found in a saved log
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { gunzipSync, gzipSync } from 'node:zlib';

const args = process.argv.slice(2);
if (args[0] === '--read') {
	const [, log, dir] = args;
	mkdirSync(dir, { recursive: true });
	let name = null;
	let body = '';
	for (const raw of readFileSync(log, 'utf8').split(/\r?\n/)) {
		const line = raw.replace(/^\S+Z /, ''); // the timestamp GitHub puts before every line
		const begin = /^-----BEGIN RESULT ([\w.-]+)-----$/.exec(line);
		if (begin) {
			name = basename(begin[1]);
			body = '';
		} else if (name && line === '-----END RESULT-----') {
			const text = gunzipSync(Buffer.from(body, 'base64')).toString('utf8');
			JSON.parse(text);
			writeFileSync(join(dir, name), text);
			console.log(`wrote ${join(dir, name)}`);
			name = null;
		} else if (name) body += line;
	}
} else {
	for (const file of args) {
		const text = gzipSync(readFileSync(file), { level: 9 }).toString('base64');
		console.log(`-----BEGIN RESULT ${basename(file)}-----`);
		console.log(text.replace(/.{1,2000}/g, '$&\n').trimEnd());
		console.log('-----END RESULT-----');
	}
}
