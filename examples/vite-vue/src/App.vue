<!-- SPDX-License-Identifier: MIT -->
<script setup>
import { computed, ref } from "vue";
import { NitroViewer } from "@nitro-xml/vue";

const FORMATS = [
  { id: "xlsx", name: "cells_1k.xlsx", url: "/fixtures/cells_1k.xlsx" },
  { id: "docx", name: "pages_10.docx", url: "/fixtures/pages_10.docx" },
  { id: "pptx", name: "slides_10.pptx", url: "/fixtures/slides_10.pptx" },
];
const format = ref("xlsx");
const ready = ref(false);
const dirty = ref(false);
const status = ref("idle");
const viewer = ref(null);
const sent = ref(0);
const pane = ref(null);
// Extension API: a "Send to review" ribbon button and a pane listing the document's headings.
const commands = [
  {
    id: "acme.send-review",
    label: "Send to review",
    tooltip: "Send this document to review",
    icon: '<svg viewBox="0 0 24 24"><path d="M4 12l16-8-6 16-3-6z" fill="none" stroke="currentColor" stroke-width="2"/></svg>',
    onClick: () => { sent.value++; },
  },
];
const panes = [
  {
    id: "acme.headings",
    title: "Headings",
    render: async (box, ctx) => {
      const c = await ctx.element.getContent();
      const items = c.outline || c.slides || c.sheets || [];
      box.replaceChildren(...items.map((h) => Object.assign(document.createElement("div"), { textContent: h.text || h.title || h.name || "" })));
    },
  },
];
const entry = computed(() => FORMATS.find((f) => f.id === format.value));

function pick(id) {
  ready.value = false;
  dirty.value = false;
  status.value = "loading";
  format.value = id;
}

async function edit() {
  const v = viewer.value;
  status.value = "editing";
  if (format.value === "xlsx") {
    await v.applyEdit({ command: "setCellInput", sheet: 0, row: 0, col: 0, text: "NxVue" });
  } else if (format.value === "pptx") {
    // Keys with nothing selected are ignored (editorKey reports handled:false), so edit the title explicitly.
    await v.applyEdit({ command: "setShapeText", slideIndex: 0, elementIndex: 0, text: "NxVue" });
  } else {
    v.element.focus();
    for (const key of ["N", "x"]) {
      await v.element.document.editorKey(
        { key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false },
        false,
      );
    }
  }
  // Programmatic edits fire no key events; nudge the element's dirty tracker like a user input would.
  v.element.dispatchEvent(new Event("input"));
  status.value = "edited";
}

async function save() {
  const bytes = await viewer.value.save();
  window.__nitroLastSave = bytes;
  status.value = `saved:${bytes.byteLength}`;
}
</script>

<template>
  <div style="font-family: system-ui, sans-serif; padding: 16px">
    <h1>Nitro XML · Vite + Vue</h1>
    <div style="display: flex; gap: 8px; margin-bottom: 12px">
      <button
        v-for="f in FORMATS"
        :key="f.id"
        type="button"
        :data-testid="`format-${f.id}`"
        :aria-pressed="format === f.id"
        @click="pick(f.id)"
      >
        {{ f.id }}
      </button>
      <button type="button" data-testid="edit" :disabled="!ready" @click="edit">Edit</button>
      <button type="button" data-testid="toggle-headings" :disabled="!ready" @click="pane = pane ? null : 'acme.headings'">Headings pane</button>
      <button type="button" data-testid="save" :disabled="!ready" @click="save">Save</button>
    </div>
    <div data-testid="status">{{ status }} · ready={{ ready ? "yes" : "no" }} · dirty={{ dirty ? "yes" : "no" }} · sent={{ sent }}</div>
    <div style="height: 520px; border: 1px solid #ccc; margin-top: 12px">
      <NitroViewer
        ref="viewer"
        :src="entry.url"
        :file-name="entry.name"
        editable
        :commands="commands"
        :panes="panes"
        :active-pane="pane"
        @pane-change="pane = $event.open ? $event.id : null"
        mode="embedded"
        style="height: 100%"
        @ready="ready = true; status = 'ready'"
        @dirty-change="dirty = $event"
        @change="status = `saved:${$event.byteLength}`"
        @error="status = `error:${$event.message}`"
      />
    </div>
  </div>
</template>
