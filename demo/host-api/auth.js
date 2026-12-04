// SPDX-License-Identifier: MIT
import * as loader from '../nitro-xml/loader/index.js';
const params = new URLSearchParams(location.search);
window.errors = [];
try {
  await loader.initCore({ fontSource: false });
  loader.defineNitroXlsx();
  const el = document.createElement('nitro-xlsx');
  el.id = 'viewer';
  el.setAttribute('readonly', 'true');
  document.querySelector('#editor').append(el);
  const token = params.get('token');
  const opts = params.get('mode') === 'fetch'
    ? { fetch: (url, init) => fetch(url, { ...init, headers: { ...init.headers, Authorization: `Bearer ${token}` } }) }
    : { headers: () => ({ Authorization: `Bearer ${token}` }) };
  await el.loadUrl(params.get('doc'), opts);
  window.ready = true;
} catch (error) { window.errors.push(String(error)); window.failure = { code: error.code, message: error.message }; }
