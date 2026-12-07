<!-- SPDX-License-Identifier: MIT -->
# Vanilla importmap example (no build step)

Opens `.docx`, `.xlsx`, and `.pptx` in plain HTML using `<script type="importmap">`
and `<script type="module">` with zero bundler and zero build step.

## Run locally

```bash
# From the repository root (requires packages/nitro-xml/pkg from scripts/build-wasm.sh):
python3 -m http.server 4567 --bind 127.0.0.1
# Open http://127.0.0.1:4567/examples/vanilla-importmap/
```

## Using a CDN instead of local files

Replace the relative paths in the `<script type="importmap">` with CDN URLs
(for example unpkg or jsDelivr):

```html
<script type="importmap">
{
  "imports": {
    "nitro-xml": "https://unpkg.com/nitro-xml@0.4.0/index.js",
    "nitro-xml/loader": "https://unpkg.com/nitro-xml@0.4.0/loader/index.js",
    "nitro-xml/xlsx-grid-css.js": "https://unpkg.com/nitro-xml@0.4.0/styles/xlsx-grid-css.js"
  }
}
</script>
```

The loader resolves `nitro_xml_wasm.js`, `nitro_xml_wasm_bg.wasm`, `worker.js`,
and `lazy/*.js` relative to `import.meta.url`, so no extra bundler config is
needed.

## Playwright smoke test

```bash
cd examples/vanilla-importmap
npm install --no-fund --no-audit
npx playwright install chromium
npm test
```

`scripts/ci/consumer_smoke.sh` also runs this suite against the packed
`nitro-xml` npm tarball served by `python3 -m http.server`.
