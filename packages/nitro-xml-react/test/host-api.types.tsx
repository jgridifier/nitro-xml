// SPDX-License-Identifier: MIT
// Catches: #681 — <NitroViewer> had no onHyperlink prop although nitro-hyperlink
// is the only way a host learns about link clicks.
// Run: `npm run test:types` (tsc --noEmit, strict).
import { useRef } from "react";
import { NitroViewer, type NitroViewerHandle } from "../src/NitroViewer";
import type { NitroHyperlinkDetail } from "nitro-xml/loader";

export function EditorWithLinks({ file }: { file: File }): React.ReactElement {
  const ref = useRef<NitroViewerHandle>(null);
  return (
    <NitroViewer
      ref={ref}
      file={file}
      fileName="report.docx"
      editable
      mode="embedded"
      style={{ height: 600 }}
      onReady={(el) => {
        const tag: string = el.tagName;
        void tag;
      }}
      onHyperlink={(detail: NitroHyperlinkDetail) => {
        const href: string = detail.href;
        const text: string = detail.text;
        void href;
        void text;
      }}
      onChange={(bytes) => {
        const saved: Uint8Array = bytes;
        void saved;
      }}
      onError={(e) => {
        const message: string = e.message;
        void message;
      }}
    />
  );
}

// Catches: #603 — `ref.current.element` typed as a bare HTMLElement, so `dirty`, `readonly` or `theme` needed a cast.
export function elementMembers(handle: NitroViewerHandle): boolean {
  const el = handle.element;
  if (!el) return false;
  el.readonly = false;
  void el.getSelection();
  return el.dirty;
}
