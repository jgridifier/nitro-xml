// SPDX-License-Identifier: MIT
// The compressed mode of the perf server (perf/stages/run.mjs --compress) must send what a deployed app sends:
// brotli when asked for, gzip otherwise, the raw file when neither is accepted, and bytes that decode to the file.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { brotliDecompressSync, gunzipSync } from 'node:zlib';
import { request } from 'node:http';
import { startServer, REPO } from '../server.mjs';

const get = (url, acceptEncoding) => new Promise((ok, fail) => {
  const req = request(url, { headers: { 'accept-encoding': acceptEncoding } }, (res) => {
    const parts = [];
    res.on('data', (c) => parts.push(c));
    res.on('end', () => ok({ headers: res.headers, body: Buffer.concat(parts) }));
  });
  req.on('error', fail);
  req.end();
});

test('compressed mode sends brotli, gzip or the raw file by what the browser accepts', async () => {
  const path = 'perf/server.mjs';
  const raw = readFileSync(join(REPO, path));
  const s = await startServer({ compress: true });
  try {
    const br = await get(`${s.origin}/${path}`, 'gzip, deflate, br');
    assert.equal(br.headers['content-encoding'], 'br');
    assert.equal(Number(br.headers['content-length']), br.body.length);
    assert.ok(br.body.length < raw.length);
    assert.deepEqual(brotliDecompressSync(br.body), raw);
    const gz = await get(`${s.origin}/${path}`, 'gzip, deflate');
    assert.equal(gz.headers['content-encoding'], 'gzip');
    assert.deepEqual(gunzipSync(gz.body), raw);
    const plain = await get(`${s.origin}/${path}`, '');
    assert.equal(plain.headers['content-encoding'], undefined);
    assert.deepEqual(plain.body, raw);
    assert.deepEqual(s.served, { br: 1, gzip: 1, identity: 1 });
  } finally {
    await s.close();
  }
});

test('without compressed mode every file goes out raw', async () => {
  const s = await startServer();
  try {
    const r = await get(`${s.origin}/perf/server.mjs`, 'br');
    assert.equal(r.headers['content-encoding'], undefined);
  } finally {
    await s.close();
  }
});
