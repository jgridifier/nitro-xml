// SPDX-License-Identifier: MIT
/** Agent kit for Nitro XML documents: tools, stable addresses and dry-run previews. See docs/agent-api.md. */

export type NitroFormat = "xlsx" | "docx" | "pptx";

/** An MCP-style tool definition (also fits Anthropic `tools` and OpenAI function calling). */
export interface NitroAgentTool {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
}

/** A tool call as a model emits it. `args` is accepted as an alias of `arguments`. */
export interface NitroToolCall {
  name: string;
  arguments?: Record<string, unknown>;
  args?: Record<string, unknown>;
}

export interface NitroKitError {
  /** e.g. `unknown_tool`, `bad_address`, `bad_argument`, `read_only`, or the engine's own code. */
  code: string;
  message: string;
}

/** The applyEdit spec a call resolved to: addresses replaced by indexes. */
export type NitroAppliedSpec = { command: string } & Record<string, unknown>;

export type NitroToolResult =
  | { ok: true; data: unknown }
  | { ok: true; applied: NitroAppliedSpec }
  | { ok: false; error: NitroKitError };

/**
 * One difference between the document before and after the previewed calls. `at` is a stable address:
 * an xlsx cell (`Data!C2`) or `sheet:<name>`; a docx block id (`p12`); `slide:<i>`, `slide:<i>:notes`
 * or `slide:<i>:<shapeId>` for pptx.
 */
export interface NitroChange {
  kind: "added" | "changed" | "removed";
  at: string;
  before?: unknown;
  after?: unknown;
  /** One short line for a review list, e.g. `Data!C2: 41 → 42` or `slide 1, Title 1: formatting`. */
  summary: string;
}

/** The `summary` line of a preview change. */
export function describeChange(change: Omit<NitroChange, "summary">): string;

export type NitroPreview =
  | { ok: true; applied: NitroAppliedSpec[]; changes: NitroChange[] }
  | { ok: false; error: NitroKitError; failedAt?: number; applied?: NitroAppliedSpec[]; changes?: NitroChange[] };

export type NitroApplyResult =
  /** `changes`: what the calls did, from the dry run (absent with `{ validate: false }`). */
  | { ok: true; applied: NitroAppliedSpec[]; changes?: NitroChange[] }
  | { ok: false; error: NitroKitError; failedAt?: number; applied: NitroAppliedSpec[] };

export interface NitroAgentKit {
  readonly format: NitroFormat;
  readonly version: 1;
  /** Tools for this document's format: the reads (`get_content`, `get_range`, `find_text`, `get_document_theme`) and every edit command. */
  readonly tools: NitroAgentTool[];
  /** Run one tool call on the live document. Edits are undoable and mark the document dirty, like a user's. Never rejects. */
  call(name: string, args?: Record<string, unknown>): Promise<NitroToolResult>;
  /** Run edit calls on a scratch copy and return what they would change. The live document is untouched. */
  preview(calls: NitroToolCall[]): Promise<NitroPreview>;
  /** Apply edit calls in order. With `validate` (default true) they run on a scratch copy first, and a failure applies nothing. */
  apply(calls: NitroToolCall[], opts?: { validate?: boolean }): Promise<NitroApplyResult>;
  /** The applyEdit spec a call stands for, without running it. Rejects with a NitroError on a bad tool or address. */
  resolve(name: string, args?: Record<string, unknown>): Promise<NitroAppliedSpec>;
}

export interface NitroAgentKitOptions {
  /** Required for a raw wasm `Handle` or session whose format cannot be read from it. */
  format?: NitroFormat;
  /** File name used for the scratch copy (its extension picks the format). */
  name?: string;
  /** Opens the scratch copy for `preview` / `apply`. Defaults to a main-thread wasm `Handle`. */
  openScratch?: (bytes: Uint8Array, name: string) => Promise<unknown>;
}

export const AGENT_KIT_VERSION: 1;

/** Wrap a `<nitro-xlsx|docx|pptx>` element (edits need `readonly="false"`), a document session or a wasm `Handle`. */
export function createAgentKit(target: unknown, opts?: NitroAgentKitOptions): NitroAgentKit;
/** The tool list for a format, without a document (to register tools before a file is open). */
export function toolsFor(format: NitroFormat): NitroAgentTool[];

export function parseCell(address: string): { sheet: string | undefined; row: number; col: number };
export function splitSheet(address: string): { sheet: string | undefined; ref: string };
export function colName(col: number): string;
export function cellAddress(sheet: string, row: number, col: number): string;
