Part of #738

Adds `NitroOpenOptions.signal` for loadUrl/loadBuffer/loadFile. Abort rejects with `AbortError` (`code: "aborted"`), terminates the parsing worker and parks a fresh one, aborts the fetch, emits no `error` event, and leaves the element empty and reusable. New code is in `lazy/abort.js` (eager budget unchanged, see gate output).

Not done: cooperative cancellation inside the Rust parse. `openDocument` is one synchronous wasm call, so the worker cannot observe a message mid-parse; abort terminates the worker instead. Row-block checkpoints need a SharedArrayBuffer flag read from the Rust core, which is a follow-up. Hence "Part of", not "Closes".
No UI change, no screenshots.
