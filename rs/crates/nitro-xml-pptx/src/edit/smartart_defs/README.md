<!-- SPDX-License-Identifier: MIT -->
# SmartArt definition parts

PowerPoint's own definitions for the six layouts the editor lays out (#1442), and the default colours and style, as
PowerPoint saves them into every file that holds a diagram. A diagram we write carries them so desktop PowerPoint
opens it as SmartArt and lays it out with its own engine. They are data, written into the package as they are.

| File | `uniqueId` | Taken from |
| --- | --- | --- |
| layout-default.xml | layout/default (Basic Block List) | fixtures/upstream/pptx/61fc791e15c0_three-d-smartart.pptx, ppt/diagrams/layout3.xml |
| layout-vList5.xml | layout/vList5 (Vertical Block List) | fixtures/real/pptx/poi-60810.pptx, ppt/diagrams/layout3.xml |
| layout-process1.xml | layout/process1 (Basic Process) | fixtures/real/pptx/python-pptx-shp-shapes.pptx, ppt/diagrams/layout1.xml |
| layout-cycle2.xml | layout/cycle2 (Basic Cycle) | fixtures/upstream/pptx/0d9a8eaf2de4_smartart-chart-table-mix.pptx, ppt/diagrams/layout2.xml |
| layout-orgChart1.xml | layout/orgChart1 (Organization Chart) | fixtures/upstream/pptx/091abf411e47_smartart-orgchart-assistants.pptx, ppt/diagrams/layout1.xml |
| layout-venn1.xml | layout/venn1 (Basic Venn) | fixtures/upstream/pptx/61fc791e15c0_three-d-smartart.pptx, ppt/diagrams/layout71.xml |
| colors-accent1_2.xml | colors/accent1_2 | fixtures/real/pptx/poi-60810.pptx, ppt/diagrams/colors3.xml |
| quickStyle-simple1.xml | quickstyle/simple1 | fixtures/real/pptx/poi-60810.pptx, ppt/diagrams/quickStyle1.xml |

The fixtures' sources and licences are in `fixtures/manifest.json`.
