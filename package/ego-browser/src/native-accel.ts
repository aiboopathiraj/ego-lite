import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export type LegacyHelpDoc = {
  name: string;
  signature: string;
  description: string | null;
  params: Array<{
    name: string;
    type: string | null;
    description: string | null;
    optional: boolean;
    rest: boolean;
    default: string | null;
  }>;
  returns: string | null;
  async: boolean;
};

export type NativeAccel = {
  backend: "napi" | "wasm";
  compactSnapshotContent(content: string): string;
  rewriteSnapshotRefIds(
    content: string,
    pairs: Array<[string, string]>,
  ): string;
  iframeDescendantRefIds(content: string): string[];
  beginDarwinClipboard?(text: string, html?: string): number;
  finishDarwinClipboard?(handle: number): "restored" | "changed";
  extractLegacyHelpDocs?(source: string): string;
};

type WasmExports = {
  memory: WebAssembly.Memory;
  ego_alloc(len: number): number;
  ego_dealloc(ptr: number, cap: number): void;
  ego_result_len(): number;
  ego_compact_snapshot(ptr: number, len: number): number;
  ego_rewrite_refs(ptr: number, len: number): number;
  ego_iframe_refs(ptr: number, len: number): number;
};

let cached: NativeAccel | null | undefined;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

export function nativeAccel(): NativeAccel | null {
  if (process.env.EGO_DISABLE_NATIVE_ACCEL === "1") {
    return null;
  }
  if (cached !== undefined) {
    return cached;
  }

  const here = dirname(fileURLToPath(import.meta.url));
  const preferWasm = process.env.EGO_PREFER_WASM === "1";

  if (!preferWasm) {
    const nodeCandidates = [
      resolve(here, "ego_native.node"),
      resolve(here, "../native/ego_native.node"),
      resolve(here, "../../native/ego_native.node"),
    ];
    try {
      const req = createRequire(import.meta.url);
      for (const candidate of nodeCandidates) {
        if (!existsSync(candidate)) continue;
        try {
          const mod = req(candidate) as Omit<NativeAccel, "backend">;
          if (mod && typeof mod.compactSnapshotContent === "function") {
            cached = { ...mod, backend: "napi" };
            return cached;
          }
        } catch {
          // Team-ID library validation inside Apple-signed hosts falls through to WASM.
        }
      }
    } catch {
      // Ignore createRequire resolution failures and try WASM.
    }
  }

  const wasmCandidates = [
    resolve(here, "ego_accel.wasm"),
    resolve(here, "../native/ego_accel.wasm"),
    resolve(here, "../../native/ego_accel.wasm"),
  ];
  for (const candidate of wasmCandidates) {
    if (!existsSync(candidate)) continue;
    try {
      const bytes = readFileSync(candidate);
      const module = new WebAssembly.Module(bytes);
      const instance = new WebAssembly.Instance(module, {});
      const exports = instance.exports as unknown as WasmExports;
      cached = wrapWasmExports(exports);
      return cached;
    } catch {
      // Try next candidate or fall back to JS.
    }
  }

  cached = null;
  return null;
}

function wrapWasmExports(exports: WasmExports): NativeAccel {
  const callStringFn = (
    fn: (ptr: number, len: number) => number,
    input: string,
  ): string => {
    const encoded = encoder.encode(input);
    const inPtr = exports.ego_alloc(encoded.length);
    try {
      new Uint8Array(exports.memory.buffer, inPtr, encoded.length).set(encoded);
      const outPtr = fn(inPtr, encoded.length);
      const outLen = exports.ego_result_len();
      const outBytes = new Uint8Array(exports.memory.buffer, outPtr, outLen);
      return decoder.decode(outBytes);
    } finally {
      exports.ego_dealloc(inPtr, encoded.length);
    }
  };

  return {
    backend: "wasm",
    compactSnapshotContent: (content) =>
      callStringFn(exports.ego_compact_snapshot, content),
    rewriteSnapshotRefIds: (content, pairs) =>
      callStringFn(
        exports.ego_rewrite_refs,
        JSON.stringify({ content, pairs }),
      ),
    iframeDescendantRefIds: (content) =>
      JSON.parse(callStringFn(exports.ego_iframe_refs, content)) as string[],
  };
}
