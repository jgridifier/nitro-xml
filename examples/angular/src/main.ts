// SPDX-License-Identifier: MIT
import { Component, ViewChild } from "@angular/core";
import { bootstrapApplication } from "@angular/platform-browser";
import { NitroViewerComponent, type NitroCommandDef, type NitroPaneDef, type NitroViewerError } from "@nitro-xml/angular";

declare global {
  interface Window { consumer?: NitroViewerComponent }
}

@Component({
  selector: "app-root",
  standalone: true,
  imports: [NitroViewerComponent],
  template: `
    <output id="status">{{ status }}</output>
    <output id="dirty">{{ dirty }}</output>
    <output id="sent">{{ sent }}</output>
    <button id="toggle-headings" type="button" (click)="pane = pane ? null : 'acme.headings'">Headings pane</button>
    <nitro-viewer #viewer [file]="url" [fileName]="file" [editable]="true" style="display:block;height:600px"
      (nitroReady)="onReady()" (nitroError)="onError($event)" (nitroDirtyChange)="dirty = $event"
      [commands]="commands" [panes]="panes" [activePane]="pane" (nitroPaneChange)="pane = $event.open ? $event.id : null" />`,
})
export class AppComponent {
  @ViewChild("viewer") viewer!: NitroViewerComponent;
  file = new URLSearchParams(location.search).get("file") ?? "";
  url = `/fixtures/${this.file}`;
  status = "loading";
  dirty = false;
  sent = 0;
  pane: string | null = null;
  // Extension API: a "Send to review" ribbon button and a pane listing the document's headings.
  commands: NitroCommandDef[] = [
    {
      id: "acme.send-review",
      label: "Send to review",
      tooltip: "Send this document to review",
      icon: '<svg viewBox="0 0 24 24"><path d="M4 12l16-8-6 16-3-6z" fill="none" stroke="currentColor" stroke-width="2"/></svg>',
      onClick: () => { this.sent++; },
    },
  ];
  panes: NitroPaneDef[] = [
    {
      id: "acme.headings",
      title: "Headings",
      render: async (box, ctx) => {
        const c: any = await ctx.element.getContent();
        const items = c.outline || c.slides || c.sheets || [];
        box.replaceChildren(...items.map((h: any) => Object.assign(document.createElement("div"), { textContent: h.text || h.title || h.name || "" })));
      },
    },
  ];
  onReady() {
    window.consumer = this.viewer;
    this.status = "ready";
  }
  onError(error: NitroViewerError) {
    this.status = `error: ${error.message}`;
  }
}

bootstrapApplication(AppComponent).catch((err) => console.error(err));
