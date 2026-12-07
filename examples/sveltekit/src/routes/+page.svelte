<!-- SPDX-License-Identifier: MIT -->
<script>
  import { NitroViewer } from "@nitro-xml/svelte";

  const FORMATS = [
    { id: "xlsx", name: "cells_1k.xlsx", url: "/fixtures/cells_1k.xlsx" },
    { id: "docx", name: "pages_10.docx", url: "/fixtures/pages_10.docx" },
    { id: "pptx", name: "slides_10.pptx", url: "/fixtures/slides_10.pptx" },
  ];

  let format = $state("xlsx");
  let ready = $state(false);
  let dirty = $state(false);
  let status = $state("idle");
  let savedBytes = $state(0);
  let viewer = $state();
  let sent = $state(0);
  let pane = $state(null);
  // Extension API: a "Send to review" ribbon button and a pane listing the document's headings.
  const commands = [
    {
      id: "acme.send-review",
      label: "Send to review",
      tooltip: "Send this document to review",
      icon: '<svg viewBox="0 0 24 24"><path d="M4 12l16-8-6 16-3-6z" fill="none" stroke="currentColor" stroke-width="2"/></svg>',
      onClick: () => { sent++; },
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
  const entry = $derived(FORMATS.find((f) => f.id === format));

  function pick(id) {
    ready = false;
    dirty = false;
    savedBytes = 0;
    status = "loading";
    format = id;
  }

  async function editAndSave() {
    status = "editing";
    await viewer.applyEdit({ command: "setCellInput", sheet: 0, row: 0, col: 0, text: "NxSvelte" });
    const bytes = await viewer.save();
    window.__nitroLastSave = bytes;
    savedBytes = bytes.byteLength;
    status = `saved:${bytes.byteLength}`;
  }
</script>

<h1>Nitro XML · SvelteKit</h1>
<div style="display: flex; gap: 8px; margin-bottom: 12px">
  {#each FORMATS as f (f.id)}
    <button type="button" data-testid={`format-${f.id}`} aria-pressed={format === f.id} onclick={() => pick(f.id)}>{f.id}</button>
  {/each}
  <button type="button" data-testid="toggle-headings" disabled={!ready} onclick={() => (pane = pane ? null : "acme.headings")}>Headings pane</button>
  <button type="button" data-testid="edit-save" disabled={!ready || format !== "xlsx"} onclick={editAndSave}>Edit + save</button>
</div>
<div data-testid="status">{status} · savedBytes={savedBytes} · dirty={dirty ? "yes" : "no"} · ready={ready ? "yes" : "no"} · sent={sent}</div>
<div style="height: 520px; border: 1px solid #ccc; margin-top: 12px">
  {#key format}
    <NitroViewer
      bind:this={viewer}
      file={entry.url}
      fileName={entry.name}
      editable
      {commands}
      {panes}
      activePane={pane}
      onPaneChange={(d) => (pane = d.open ? d.id : null)}
      style="height: 100%"
      onReady={() => ((ready = true), (status = "ready"))}
      onDirtyChange={(d) => (dirty = d)}
      onChange={(bytes) => (status = `saved:${bytes.byteLength}`)}
      onError={(err) => (status = `error:${err.code ?? ""}:${err.message}`)}
    />
  {/key}
</div>
