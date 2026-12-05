<!-- SPDX-License-Identifier: MIT -->
# SvelteKit example

Production SvelteKit (adapter-node, SSR on) hosting `@nitro-xml/svelte`. The e2e
spec checks the server-rendered HTML, opens all three formats, edits an xlsx cell
through the `bind:this` handle and saves. Wired into `scripts/ci/consumer_smoke.sh`
(packed tarballs, no workspace links). Port 4561.

Local run: copy fixtures into `static/fixtures/`, `npm install`, `npm run test:e2e`.
