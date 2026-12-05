<!-- SPDX-License-Identifier: MIT -->
# Wrapper contract

`packages/nitro-xml/wrapper-contract.json` is the single machine-readable list of what a framework wrapper (React today; Vue, Angular, Svelte in #751-#753) must expose. It is repo-internal (not published in the npm tarball) and drives each wrapper's `test/parity*` test plus the generated README props table.

## Framework naming

React names are canonical. Angular maps `onFoo` to the output `nitroFoo` (bare `error`/`change` would also catch the element's own bubbling DOM events).

## Schema (`schema: 1`)

| Key | Entry fields | Meaning |
|-----|--------------|---------|
| `elements` | `string[]` | Custom elements the wrapper hosts. |
| `props` | `name`, `type`, `element`, `notes` | Inputs forwarded to the element (attribute/property/loader call). |
| `events` | `name`, `type`, `element`, `detail`, `notes` | Host callbacks. `element` is the DOM event listened to (`null` for wrapper-only events such as `onReady`). Names are React-style; other frameworks map them to their own convention. |
| `methods` | `name`, `type`, `element`, `notes` | Members of the imperative handle. |
| `deferred` | `name`, `element`, `blockedBy`, `notes` | Required by the roadmap but unavailable on the element today (`onCommand`, #590). Moves to `events` once the element ships it. |

React README props tables are generated: `node packages/nitro-xml-react/scripts/gen-readme-props.mjs` (`--check` to verify). A wrapper test must fail for every contract entry the wrapper lacks.
