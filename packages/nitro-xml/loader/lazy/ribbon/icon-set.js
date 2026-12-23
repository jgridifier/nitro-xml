// SPDX-License-Identifier: MIT
// Insert > Icons (#1434): slide icons drawn for this project (24 x 24, round strokes), grouped like PowerPoint's
// gallery. Each entry is [name, search words, inner markup]; `iconSvg` wraps it in a standalone SVG for the slide,
// drawn in black at one inch like PowerPoint's icons. A host can add its own with `el.iconSet` (see icon-dialog.js).

export const ICON_GROUPS = [
  [
    "People",
    [
      ["Person", "user profile account", '<circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/>'],
      ["People", "team group users", '<circle cx="9" cy="8" r="3.5"/><path d="M2 20a7 7 0 0 1 14 0"/><circle cx="17" cy="9" r="2.5"/><path d="M17 14a5 5 0 0 1 5 5"/>'],
      ["Handshake", "deal agreement partner", '<path d="M2 11l4-4 4 2 3-2 3 1 6 4"/><path d="M6 13l4 4a2 2 0 0 0 3 0l5-5"/><path d="M9 14l2 2M12 12l2 2"/>'],
      ["Speaker", "presenter talk podium", '<circle cx="12" cy="5" r="3"/><path d="M6 21v-6a6 6 0 0 1 12 0v6"/><path d="M4 21h16"/>'],
    ],
  ],
  [
    "Business",
    [
      ["Bar chart", "graph statistics data growth", '<path d="M3 21h18M6 17v-6M11 17V7M16 17v-9M21 17V4"/>'],
      ["Trend up", "growth increase arrow", '<path d="M3 17l6-6 4 4 8-8"/><path d="M15 7h6v6"/>'],
      ["Pie chart", "share segment", '<path d="M12 3a9 9 0 1 0 9 9h-9z"/><path d="M15 3.5A9 9 0 0 1 20.5 9H15z"/>'],
      ["Target", "goal aim objective", '<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="5"/><circle cx="12" cy="12" r="1"/>'],
      ["Briefcase", "work job business", '<rect x="3" y="7" width="18" height="13" rx="2"/><path d="M9 7V5a2 2 0 0 1 2-2h2a2 2 0 0 1 2 2v2M3 13h18"/>'],
      ["Money", "dollar cash price cost", '<rect x="2" y="6" width="20" height="12" rx="2"/><circle cx="12" cy="12" r="3"/><path d="M6 10v4M18 10v4"/>'],
      ["Trophy", "award win prize", '<path d="M8 4h8v6a4 4 0 0 1-8 0z"/><path d="M8 6H4a3 3 0 0 0 4 4M16 6h4a3 3 0 0 1-4 4M12 14v4M8 21h8M9 18h6"/>'],
      ["Rocket", "launch start fast", '<path d="M12 3c4 2 6 6 5 11l-2 3H9l-2-3C6 9 8 5 12 3z"/><circle cx="12" cy="10" r="2"/><path d="M9 17l-2 4 3-1M15 17l2 4-3-1"/>'],
      ["Lightbulb", "idea innovation think", '<path d="M9 17h6M10 21h4"/><path d="M8 14a6 6 0 1 1 8 0c-1 1-1 2-1 3H9c0-1 0-2-1-3z"/>'],
      ["Puzzle", "solution fit strategy", '<path d="M4 8h4a2 2 0 1 1 4 0h4v4a2 2 0 1 1 0 4v4H4z"/>'],
    ],
  ],
  [
    "Communication",
    [
      ["Mail", "email letter message", '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 7l9 6 9-6"/>'],
      ["Chat", "message talk conversation", '<path d="M4 4h16v12H9l-5 4z"/><path d="M8 9h8M8 12h5"/>'],
      ["Phone", "call contact", '<path d="M5 3h4l2 5-3 2a11 11 0 0 0 6 6l2-3 5 2v4a2 2 0 0 1-2 2A18 18 0 0 1 3 5a2 2 0 0 1 2-2z"/>'],
      ["Megaphone", "announce marketing", '<path d="M3 10v4h3l9 5V5L6 10z"/><path d="M18 9a4 4 0 0 1 0 6M7 14l1 6h3l-1-5"/>'],
      ["Calendar", "date schedule event", '<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4"/>'],
      ["Clock", "time hour deadline", '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 3"/>'],
    ],
  ],
  [
    "Technology",
    [
      ["Laptop", "computer device", '<rect x="5" y="5" width="14" height="10" rx="1"/><path d="M2 19h20l-2-4H4z"/>'],
      ["Mobile", "phone smartphone app", '<rect x="7" y="2" width="10" height="20" rx="2"/><path d="M11 18h2"/>'],
      ["Cloud", "storage online", '<path d="M7 18h11a4 4 0 0 0 0-8 6 6 0 0 0-11.5 1.5A3.5 3.5 0 0 0 7 18z"/>'],
      ["Gear", "settings process", '<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1"/>'],
      ["Lock", "security private safe", '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>'],
      ["Shield", "protect security trust", '<path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z"/><path d="M9 12l2 2 4-4"/>'],
      ["Database", "data server storage", '<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 1.7 3.6 3 8 3s8-1.3 8-3V5M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>'],
      ["Link", "chain connect url", '<path d="M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1"/><path d="M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1"/>'],
    ],
  ],
  [
    "Places and travel",
    [
      ["Globe", "world international earth", '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18"/>'],
      ["Location", "map pin place", '<path d="M12 21s7-6 7-12a7 7 0 0 0-14 0c0 6 7 12 7 12z"/><circle cx="12" cy="9" r="2.5"/>'],
      ["Home", "house building", '<path d="M3 11l9-8 9 8"/><path d="M5 9v12h14V9M10 21v-6h4v6"/>'],
      ["Building", "office company city", '<path d="M4 21V5l8-2v18M12 8h8v13M2 21h20M7 8h2M7 12h2M7 16h2M15 12h2M15 16h2"/>'],
      ["Airplane", "travel flight trip", '<path d="M10 3l2 0 2 7 7 3v2l-7-1-1 5 2 2v1l-4-1-4 1v-1l2-2-1-5-7 1v-2l7-3z"/>'],
      ["Truck", "delivery shipping logistics", '<path d="M2 6h12v10H2zM14 10h4l3 3v3h-7z"/><circle cx="6" cy="18" r="2"/><circle cx="17" cy="18" r="2"/>'],
    ],
  ],
  [
    "Nature",
    [
      ["Leaf", "green eco environment", '<path d="M5 19C5 9 11 4 20 4c0 9-5 15-15 15z"/><path d="M5 19l8-8"/>'],
      ["Sun", "weather day bright", '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M5 19l1.5-1.5M17.5 6.5L19 5"/>'],
      ["Lightning", "energy power fast", '<path d="M13 2L4 14h7l-1 8 9-12h-7z"/>'],
      ["Water drop", "water liquid", '<path d="M12 3s7 7.5 7 12a7 7 0 0 1-14 0c0-4.5 7-12 7-12z"/>'],
      ["Tree", "forest growth", '<path d="M12 22v-6"/><path d="M12 2l6 8h-3l4 6H5l4-6H6z"/>'],
    ],
  ],
  [
    "Symbols",
    [
      ["Check", "done yes complete tick", '<circle cx="12" cy="12" r="9"/><path d="M8 12l3 3 5-6"/>'],
      ["Cross", "no wrong cancel", '<circle cx="12" cy="12" r="9"/><path d="M9 9l6 6M15 9l-6 6"/>'],
      ["Star", "favorite rating best", '<path d="M12 3l2.8 5.7 6.2.9-4.5 4.4 1 6.2L12 17.3 6.5 20.2l1-6.2L3 9.6l6.2-.9z"/>'],
      ["Heart", "love like health", '<path d="M12 20s-8-5-8-11a4.5 4.5 0 0 1 8-2.8A4.5 4.5 0 0 1 20 9c0 6-8 11-8 11z"/>'],
      ["Warning", "alert caution risk", '<path d="M12 3l10 18H2z"/><path d="M12 10v5M12 18v.5"/>'],
      ["Info", "information help", '<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.5v.5"/>'],
      ["Question", "help faq ask", '<circle cx="12" cy="12" r="9"/><path d="M9.5 9a2.5 2.5 0 1 1 3.5 2.3c-.6.3-1 .9-1 1.7v.5M12 17v.5"/>'],
      ["Flag", "milestone goal country", '<path d="M5 21V4M5 4h12l-2 4 2 4H5"/>'],
      ["Search", "find magnify look", '<circle cx="11" cy="11" r="7"/><path d="M16 16l5 5"/>'],
      ["Document", "file page report", '<path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4M9 12h6M9 16h6"/>'],
    ],
  ],
  [
    "Arrows",
    [
      ["Arrow right", "next forward", '<path d="M4 12h16M14 6l6 6-6 6"/>'],
      ["Arrow up", "rise increase", '<path d="M12 20V4M6 10l6-6 6 6"/>'],
      ["Arrow down", "fall decrease", '<path d="M12 4v16M6 14l6 6 6-6"/>'],
      ["Cycle", "refresh repeat loop process", '<path d="M20 12a8 8 0 0 1-14 5.3M4 12a8 8 0 0 1 14-5.3"/><path d="M18 3v4h-4M6 21v-4h4"/>'],
      ["Split", "branch fork options", '<path d="M4 12h6l6-6h4M10 12l6 6h4M17 3l3 3-3 3M17 15l3 3-3 3"/>'],
    ],
  ],
];

/** A standalone SVG of one icon, one inch at 96 px, black strokes as PowerPoint's icons come. */
export const iconSvg = (markup, color = "#000000") =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96" viewBox="0 0 24 24" fill="none" stroke="${color}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">${markup}</svg>`;
