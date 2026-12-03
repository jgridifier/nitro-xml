// SPDX-License-Identifier: MIT
// Catches: published declaration entry points that cannot resolve under Node ESM.
import type { Handle } from 'nitro-xml';
import type { NitroViewerHandle, NitroViewerProps } from '@nitro-xml/react';
export type Consumer = { engine: Handle; viewer: NitroViewerHandle; props: NitroViewerProps };
// README snippet: GRID_CSS must be typed under strict TS (#637).
import { GRID_CSS } from 'nitro-xml/xlsx-grid-css.js';
export const gridCss: string = GRID_CSS;

// #681: the README "CSP and host-controlled hyperlinks" example must compile
// under strict TS with no casts — querySelector returns the typed element
// class and nitro-* listeners receive their typed CustomEvent detail.
import {
  initCore,
  defineNitroDocx,
  type NitroDocxElement,
  type NitroXlsxElement,
  type NitroPptxElement,
  type NitroXmlElement,
  type NitroHyperlinkDetail,
  type NitroChangeDetail,
  type NitroModeDetail,
  type NitroFindDetail,
} from 'nitro-xml/loader';

export async function hyperlinkHostExample(): Promise<void> {
  await initCore({ fontSource: false });
  defineNitroDocx();
  const viewer = document.querySelector('nitro-docx');
  viewer?.addEventListener('nitro-hyperlink', (event) => {
    const { href, text } = event.detail;
    const preview = document.querySelector('#link-preview');
    if (preview) preview.textContent = `${text}: ${href}`;
  });
  await viewer?.loadUrl('/documents/report.docx');
}

export const typedElements: {
  docx: NitroDocxElement | null;
  xlsx: NitroXlsxElement | null;
  pptx: NitroPptxElement | null;
  xml: NitroXmlElement | null;
  created: NitroXlsxElement;
} = {
  docx: document.querySelector('nitro-docx'),
  xlsx: document.querySelector('nitro-xlsx'),
  pptx: document.querySelector('nitro-pptx'),
  xml: document.querySelector('nitro-xml'),
  created: document.createElement('nitro-xlsx'),
};

export function nitroEventListeners(el: NitroDocxElement): void {
  el.addEventListener('nitro-hyperlink', (e) => {
    const detail: NitroHyperlinkDetail = e.detail;
    const href: string = detail.href;
    const text: string = detail.text;
    void href;
    void text;
  });
  el.addEventListener('nitro-change', (e) => {
    const detail: NitroChangeDetail = e.detail;
    const dirty: boolean = detail.dirty;
    void dirty;
  });
  el.addEventListener('nitro-mode', (e) => {
    const detail: NitroModeDetail = e.detail;
    const readonly: boolean = detail.readonly;
    void readonly;
  });
  el.addEventListener('nitro-save', (e) => {
    const bytes: Uint8Array = e.detail;
    void bytes;
  });
  el.addEventListener('nitro-copy', (e) => {
    const text: string = e.detail;
    void text;
  });
  el.addEventListener('nitro-find', (e) => {
    const detail: NitroFindDetail = e.detail;
    const count: number = detail.count;
    const query: string = detail.query;
    if (detail.current) {
      const row: number = detail.current.row;
      void row;
    }
    void count;
    void query;
  });
}

// #681: <NitroViewer> exposes onHyperlink with the typed detail.
export const viewerProps: NitroViewerProps = {
  file: null,
  onHyperlink: (detail: NitroHyperlinkDetail) => {
    const href: string = detail.href;
    void href;
  },
};
