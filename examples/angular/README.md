<!-- SPDX-License-Identifier: MIT -->
# Angular demo (`@nitro-xml/angular`)

Standalone `<nitro-viewer>` on Angular 17 with zone.js, built with the esbuild `application` builder. `scripts/ci/consumer_smoke.sh` installs the packed tarballs, builds this app and drives it with Playwright (`angular.spec.js`: open, `applyEdit`, `save`, then Open XML SDK + LibreOffice validation).

Static assets: the `nitro-xml` loader resolves its worker and WASM with `new URL(…, import.meta.url)`, which the Angular builders do not bundle (the webpack builder bakes a `file://` URL). `angular.json` therefore copies `node_modules/nitro-xml/loader/*.js` to the site root and `pkg/nitro_xml_wasm*` to `/pkg`, where the relative URLs resolve from the emitted chunks. Copy the same `assets` entries into your app.

Local run (from a checkout, after `npm run build` in `packages/nitro-xml-angular`):

```
npm install && npm run build && npm run preview   # http://127.0.0.1:5192/?file=report.xlsx (put the file in public/fixtures/)
```
