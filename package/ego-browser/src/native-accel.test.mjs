import test from "node:test";
import assert from "node:assert/strict";

import { nativeAccel } from "../dist/src/native-accel.js";
import {
  compactSnapshotContent,
  rewriteSnapshotRefIds,
} from "../dist/src/snapshot-result.js";
import { help } from "../dist/src/help-runtime.js";

test("native Rust N-API addon loads on macOS and matches JS compaction parity", () => {
  const native = nativeAccel();
  assert.ok(native, "expected ego_native.node or ego_accel.wasm to load");

  const sample = [
    "root",
    "  container",
    "    container",
    '      button "Continue" [ref=1, loc=unstable]',
    '        text "Continue"',
    '  text "\u00A0\u200B"',
    '  text "literal [ref=9, loc=unstable]"',
    "  container",
    '    text "A"',
    '    text "B"',
    "  iframe [ref=4, loc=ambiguous]",
    "    root",
    '      textbox "Email" [ref=10]',
    "",
  ].join("\n");

  const rustOut = compactSnapshotContent(sample);
  const prev = process.env.EGO_DISABLE_NATIVE_ACCEL;
  process.env.EGO_DISABLE_NATIVE_ACCEL = "1";
  try {
    const jsOut = compactSnapshotContent(sample);
    assert.equal(rustOut, jsOut);
  } finally {
    if (prev === undefined) delete process.env.EGO_DISABLE_NATIVE_ACCEL;
    else process.env.EGO_DISABLE_NATIVE_ACCEL = prev;
  }

  const rewrites = new Map([
    ["1", "101"],
    ["10", "102"],
  ]);
  const rustRewritten = rewriteSnapshotRefIds(rustOut, rewrites);
  process.env.EGO_DISABLE_NATIVE_ACCEL = "1";
  try {
    const jsRewritten = rewriteSnapshotRefIds(rustOut, rewrites);
    assert.equal(rustRewritten, jsRewritten);
  } finally {
    if (prev === undefined) delete process.env.EGO_DISABLE_NATIVE_ACCEL;
    else process.env.EGO_DISABLE_NATIVE_ACCEL = prev;
  }
});

test("help('legacy') works with native JSDoc extraction", () => {
  const legacyList = help({ click() {}, snapshot() {} }, "legacy");
  assert.ok(Array.isArray(legacyList));
});
