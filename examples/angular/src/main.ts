// SPDX-License-Identifier: MIT
import { Component, ViewChild } from "@angular/core";
import { bootstrapApplication } from "@angular/platform-browser";
import { NitroViewerComponent, type NitroViewerError } from "@nitro-xml/angular";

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
    <nitro-viewer #viewer [file]="url" [fileName]="file" [editable]="true" style="display:block;height:600px"
      (nitroReady)="onReady()" (nitroError)="onError($event)" (nitroDirtyChange)="dirty = $event" />`,
})
export class AppComponent {
  @ViewChild("viewer") viewer!: NitroViewerComponent;
  file = new URLSearchParams(location.search).get("file") ?? "";
  url = `/fixtures/${this.file}`;
  status = "loading";
  dirty = false;
  onReady() {
    window.consumer = this.viewer;
    this.status = "ready";
  }
  onError(error: NitroViewerError) {
    this.status = `error: ${error.message}`;
  }
}

bootstrapApplication(AppComponent).catch((err) => console.error(err));
