// SPDX-License-Identifier: MIT
// Catches: published declaration entry points that cannot resolve under Node ESM.
import type { Handle } from 'nitro-xml';
import type { NitroViewerHandle, NitroViewerProps } from '@nitro-xml/react';
export type Consumer = { engine: Handle; viewer: NitroViewerHandle; props: NitroViewerProps };
// README snippet: GRID_CSS must be typed under strict TS (#637).
import { GRID_CSS } from 'nitro-xml/xlsx-grid-css.js';
export const gridCss: string = GRID_CSS;

// #681 / #750: global HTMLElementTagNameMap and HTMLElementEventMap entries for
// all nitro-* elements and events must compile under strict TS with no casts.
import {
  initCore,
  defineNitroDocx,
  defineNitroXlsx,
  defineNitroPptx,
  defineNitroXml,
  type NitroDocxElement,
  type NitroXlsxElement,
  type NitroPptxElement,
  type NitroXmlElement,
  type NitroSelection,
} from 'nitro-xml/loader';

export async function vanillaElementsAndEvents(): Promise<void> {
  await initCore({ fontSource: false });
  defineNitroXlsx();
  defineNitroDocx();
  defineNitroPptx();
  defineNitroXml();

  const selectionPromise: Promise<NitroSelection | null> = document.createElement('nitro-xlsx').getSelection();
  const xlsxEl: NitroXlsxElement = document.createElement('nitro-xlsx');
  xlsxEl.addEventListener('nitro-hyperlink', (e) => {
    const href: string = e.detail.href;
    const text: string = e.detail.text;
    void href;
    void text;
  });
  xlsxEl.addEventListener('nitro-change', (e) => {
    const dirty: boolean = e.detail.dirty;
    void dirty;
  });
  xlsxEl.addEventListener('nitro-mode', (e) => {
    const readonly: boolean = e.detail.readonly;
    void readonly;
  });
  xlsxEl.addEventListener('nitro-save', (e) => {
    const bytes: Uint8Array = e.detail;
    void bytes;
  });
  xlsxEl.addEventListener('nitro-copy', (e) => {
    const copied: string = e.detail;
    void copied;
  });
  xlsxEl.addEventListener('nitro-find', (e) => {
    const count: number = e.detail.count;
    const query: string = e.detail.query;
    const row: number | undefined = e.detail.current?.row;
    void count;
    void query;
    void row;
  });

  const docxEl: NitroDocxElement | null = document.querySelector('nitro-docx');
  const pptxEl: NitroPptxElement | null = document.querySelector('nitro-pptx');
  const xmlEl: NitroXmlElement | null = document.querySelector('nitro-xml');
  const createdDocx: NitroDocxElement = document.createElement('nitro-docx');
  const createdPptx: NitroPptxElement = document.createElement('nitro-pptx');
  const createdXml: NitroXmlElement = document.createElement('nitro-xml');
  void selectionPromise;
  void docxEl;
  void pptxEl;
  void xmlEl;
  void createdDocx;
  void createdPptx;
  void createdXml;
}
