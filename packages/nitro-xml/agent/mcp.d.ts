// SPDX-License-Identifier: MIT
/** One JSON-RPC 2.0 message as MCP sends it. */
export interface McpMessage { jsonrpc: "2.0"; id?: number | string; method?: string; params?: Record<string, unknown>; result?: unknown; error?: { code: number; message: string } }
export interface NitroMcpServerOptions {
  /** Folder the server may read and write; paths outside it (symlinks included) are refused. Default: cwd. */
  root?: string;
  /** `Handle` from `nitro-xml/wasm`, after `initSync`. */
  Handle: new (bytes: Uint8Array) => unknown;
  /** `serverInfo.name`. Default "nitro-xml". */
  name?: string;
}
export interface NitroMcpServer {
  /** Handle one message; resolves to the response, or `null` for a notification. */
  handle(message: McpMessage): Promise<McpMessage | null>;
  tools: { name: string; description: string; inputSchema: Record<string, unknown> }[];
}
export function createMcpServer(options: NitroMcpServerOptions): NitroMcpServer;
/** Serve newline-delimited JSON-RPC on the given streams (stdin / stdout by default). */
export function serveStdio(server: NitroMcpServer, input?: NodeJS.ReadableStream, output?: NodeJS.WritableStream): void;
