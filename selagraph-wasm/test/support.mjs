// Shared helpers of the browser bundle tests: where the wasm is and how the
// conformance suite is read into an in-memory file map (R8, test_files).

import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

export const repoRoot = join(here, "..", "..");

/** The wasm built from selagraph-ffi for wasm32-unknown-unknown. */
export function resolveWasm() {
  const candidates = [
    process.env.SELAGRAPH_WASM,
    join(here, "..", "selagraph.wasm"),
    join(repoRoot, "target", "wasm32-unknown-unknown", "release", "selagraph.wasm"),
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (existsSync(candidate)) return candidate;
  }
  throw new Error(
    "no selagraph.wasm found; build selagraph-ffi for wasm32-unknown-unknown or set SELAGRAPH_WASM " +
      `(tried ${candidates.join(", ")})`
  );
}

/** The workspace version declared in the root Cargo.toml. */
export function workspaceVersion() {
  const cargo = readFileSync(join(repoRoot, "Cargo.toml"), "utf8");
  const match = cargo.match(/\[workspace\.package\][\s\S]*?\nversion\s*=\s*"([^"]+)"/);
  assert.ok(match, "the workspace version is declared in Cargo.toml");
  return match[1];
}

/** Every file under `root` as `relative path -> text`, skipping `.git`. */
export function suiteFiles(root) {
  const files = {};
  const walk = (directory) => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      if (entry.name === ".git") continue;
      const full = join(directory, entry.name);
      if (entry.isDirectory()) {
        walk(full);
      } else if (entry.isFile()) {
        files[relative(root, full).split(sep).join("/")] = readFileSync(full, "utf8");
      }
    }
  };
  walk(root);
  return files;
}
