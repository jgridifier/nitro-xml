// SPDX-License-Identifier: MIT
// Catches: published declaration entry points that cannot resolve under Node ESM.
import type { Handle } from 'nitro-xml';
import type { NitroViewerHandle, NitroViewerProps } from '@nitro-xml/react';
export type Consumer = { engine: Handle; viewer: NitroViewerHandle; props: NitroViewerProps };
// README snippet: GRID_CSS must be typed under strict TS (#637).
import { GRID_CSS } from 'nitro-xml/xlsx-grid-css.js';
export const gridCss: string = GRID_CSS;
