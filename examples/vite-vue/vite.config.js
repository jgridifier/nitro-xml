// SPDX-License-Identifier: MIT
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "../..");
const PKG = join(ROOT, "packages/nitro-xml");

export default defineConfig({
  plugins: [vue()],
  resolve: {
    alias: [
      { find: "@nitro-xml/vue", replacement: join(ROOT, "packages/nitro-xml-vue/src/index.ts") },
      { find: /^nitro-xml\/loader$/, replacement: join(PKG, "loader/index.js") },
      { find: /^nitro-xml\/loader\/(.+)$/, replacement: join(PKG, "loader/$1") },
      { find: "nitro-xml/wasm", replacement: join(PKG, "pkg/nitro_xml_wasm.js") },
      { find: "nitro-xml", replacement: join(PKG, "index.js") },
    ],
  },
  server: { host: "127.0.0.1", port: 5181, strictPort: true, fs: { allow: [ROOT] } },
  optimizeDeps: { exclude: ["nitro-xml", "nitro-xml/loader", "@nitro-xml/vue"] },
  assetsInclude: ["**/*.wasm"],
});
