// SPDX-License-Identifier: MIT
// Example: <NitroViewer> inside a host app with its own dark enterprise theme (issue #849).
// The host page is styled from the same palette; the viewer chrome adopts it through the
// `theme` prop (a custom `--nx-*` token map, not a built-in preset). `?theme=default` renders the
// untouched viewer for a before/after comparison.
import { useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import { NitroViewer } from "@nitro-xml/react";
import { FOREIGN_THEME } from "./foreign-theme.js";

const FORMATS = [
  { id: "xlsx", name: "cells_1k.xlsx", url: "/fixtures/cells_1k.xlsx" },
  { id: "pptx", name: "slides_10.pptx", url: "/fixtures/slides_10.pptx" },
  { id: "docx", name: "pages_10.docx", url: "/fixtures/pages_10.docx" },
];

const host = {
  background: FOREIGN_THEME["bg-subtle"],
  color: FOREIGN_THEME.ink,
  fontFamily: FOREIGN_THEME["font-sans"],
  minHeight: "100vh",
  padding: 16,
  boxSizing: "border-box",
};

function App() {
  const params = new URLSearchParams(location.search);
  const themed = params.get("theme") !== "default";
  // `?styleToken=1`: set a token through the wrapper's `style` prop instead of `theme` (secondary path).
  const styleToken = params.get("styleToken") === "1";
  // `?toolbar=plain`: the small built-in toolbar in place of the Office ribbon.
  const toolbar = params.get("toolbar") === "plain" ? "plain" : undefined;
  const [format, setFormat] = useState(params.get("format") || "xlsx");
  const [ready, setReady] = useState(false);
  const entry = useMemo(() => FORMATS.find((f) => f.id === format) || FORMATS[0], [format]);

  return (
    <div style={host} data-testid="host-shell">
      <h1 style={{ fontSize: 18, margin: "0 0 4px" }}>Contoso Slate host app</h1>
      <p style={{ color: FOREIGN_THEME["ink-muted"], margin: "0 0 12px" }}>
        {themed ? "Viewer themed with a custom --nx-* token map." : "Viewer with no theme (library defaults)."}
      </p>
      <div style={{ display: "flex", gap: 8, marginBottom: 12 }}>
        {FORMATS.map((f) => (
          <button
            key={f.id}
            type="button"
            data-testid={`format-${f.id}`}
            aria-pressed={format === f.id}
            style={{
              background: format === f.id ? FOREIGN_THEME.sel : FOREIGN_THEME.bg,
              color: FOREIGN_THEME.ink,
              border: `1px solid ${FOREIGN_THEME.border}`,
              borderRadius: FOREIGN_THEME.radius,
              padding: "4px 10px",
              font: "inherit",
            }}
            onClick={() => {
              setReady(false);
              setFormat(f.id);
            }}
          >
            {f.id}
          </button>
        ))}
      </div>
      <div data-testid="app-status">ready={ready ? "yes" : "no"}</div>
      <div style={{ height: 600, marginTop: 12, border: `1px solid ${FOREIGN_THEME.border}` }}>
        <NitroViewer
          key={format}
          file={entry.url}
          fileName={entry.name}
          editable
          mode="full"
          toolbar={toolbar}
          theme={themed ? FOREIGN_THEME : undefined}
          onReady={() => setReady(true)}
          style={styleToken ? { height: "100%", "--nx-bg": FOREIGN_THEME.bg } : { height: "100%" }}
        />
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")).render(<App />);
