// SPDX-License-Identifier: MIT
import { initCore, defineNitroDocx } from "../nitro-xml/loader/index.js";
const status = document.querySelector('#status');
await initCore({ fontSource: false });
defineNitroDocx();
const viewer = document.createElement('nitro-docx');
viewer.id = 'viewer';
viewer.readonly = false;
document.querySelector('#mount').append(viewer);
viewer.addEventListener('error', event => { status.textContent = event.detail.message; });
const response = await fetch('../samples/paged-overflow.docx');
if (!response.ok) throw new Error(`Fixture fetch failed: ${response.status}`);
await viewer.loadFile(new File([await response.arrayBuffer()], 'report.docx'));
status.textContent = 'Opened report.docx';
document.querySelector('#blob').onclick = async () => {
  const { blob, name, type } = await viewer.saveAs();
  status.textContent = `${name} · ${type} · ${blob.size} bytes`;
};
document.querySelector('#download').onclick = () => viewer.download();
