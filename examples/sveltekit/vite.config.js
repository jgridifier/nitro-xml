// SPDX-License-Identifier: MIT
import { sveltekit } from "@sveltejs/kit/vite";
import { defineConfig } from "vite";

// The engine worker uses dynamic imports, so workers must be ES modules.
export default defineConfig({ plugins: [sveltekit()], worker: { format: "es" } });
