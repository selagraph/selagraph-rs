// Run the browser bundle in a real browser (headless Chrome).
//
// Serves browser.mjs, selagraph.wasm, browser.test.html and the conformance
// suite (as suite.json) from a temporary directory, loads the page in
// headless Chrome and waits for the page to POST its result to /result: the
// page runs the conformance suite in memory and the matrix, round_trip,
// describe, types and evaluate verbs, and reports `{ ok: true, passed, … }`.
//
//   SELAGRAPH_WASM=target/wasm32-unknown-unknown/release/selagraph.wasm \
//     node selagraph-wasm/test/browser-smoke.mjs
//
// CHROME_BIN selects the browser binary; otherwise google-chrome,
// google-chrome-stable, chromium and the macOS Chrome application are tried.

import { spawn, spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { repoRoot, resolveWasm, suiteFiles } from "./support.mjs";

const here = dirname(fileURLToPath(import.meta.url));

function findChrome() {
  if (process.env.CHROME_BIN) return process.env.CHROME_BIN;
  const candidates = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
  ];
  for (const candidate of candidates) {
    if (candidate.startsWith("/")) {
      if (existsSync(candidate)) return candidate;
      continue;
    }
    const found = spawnSync("which", [candidate], { encoding: "utf8" });
    if (found.status === 0 && found.stdout.trim()) return found.stdout.trim();
  }
  throw new Error("no Chrome found; set CHROME_BIN to a Chrome or Chromium binary");
}

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".wasm": "application/wasm",
};

const serveDir = mkdtempSync(join(tmpdir(), "selagraph-browser-smoke-"));
let server;
let browser;
try {
  copyFileSync(join(here, "..", "browser.mjs"), join(serveDir, "browser.mjs"));
  copyFileSync(join(here, "browser.test.html"), join(serveDir, "browser.test.html"));
  copyFileSync(resolveWasm(), join(serveDir, "selagraph.wasm"));
  writeFileSync(
    join(serveDir, "suite.json"),
    JSON.stringify(suiteFiles(join(repoRoot, "testsuite")))
  );

  let settle;
  const result = new Promise((done) => {
    settle = done;
  });
  server = createServer((request, response) => {
    const pathname = new URL(request.url, "http://127.0.0.1").pathname;
    if (request.method === "POST" && pathname === "/result") {
      const chunks = [];
      request.on("data", (chunk) => chunks.push(chunk));
      request.on("end", () => {
        response.writeHead(204);
        response.end();
        let value;
        try {
          value = JSON.parse(Buffer.concat(chunks).toString("utf8"));
        } catch (error) {
          value = { ok: false, error: `the result is not JSON: ${error}` };
        }
        settle(value);
      });
      return;
    }
    const name = pathname === "/" ? "/browser.test.html" : pathname;
    const file = resolve(serveDir, `.${decodeURIComponent(name)}`);
    if (!file.startsWith(resolve(serveDir)) || !existsSync(file)) {
      response.writeHead(404);
      response.end("not found");
      return;
    }
    const data = readFileSync(file);
    response.writeHead(200, {
      "content-type": MIME[extname(file)] || "application/octet-stream",
    });
    response.end(data);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const url = `http://127.0.0.1:${server.address().port}/browser.test.html`;

  const chrome = findChrome();
  browser = spawn(
    chrome,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      "--disable-dev-shm-usage",
      `--user-data-dir=${join(serveDir, ".chrome-profile")}`,
      url,
    ],
    { stdio: ["ignore", "ignore", "pipe"] }
  );
  let browserError = "";
  browser.stderr.on("data", (chunk) => {
    browserError += chunk.toString("utf8");
  });
  const closed = new Promise((done) =>
    browser.once("exit", (code) => done({ closedWith: code }))
  );
  const timeout = new Promise((fail) => {
    setTimeout(() => fail(new Error("headless Chrome timed out")), 120000).unref();
  });
  const outcome = await Promise.race([result, closed, timeout]);
  if ("closedWith" in outcome) {
    throw new Error(
      `headless Chrome exited (status ${outcome.closedWith}) before reporting: ${browserError}`
    );
  }
  if (!outcome.ok) {
    throw new Error(`the browser smoke failed: ${JSON.stringify(outcome)}\n${browserError}`);
  }
  console.log(
    `browser smoke passed: selagraph ${outcome.version}, conformance suite ${outcome.passed} passed, 0 failed`
  );
  browser.kill("SIGKILL");
  await closed;
} finally {
  if (browser && browser.exitCode === null && browser.signalCode === null) {
    browser.kill("SIGKILL");
    await new Promise((done) => browser.once("exit", done));
  }
  if (server) {
    server.closeAllConnections?.();
    await new Promise((done) => server.close(done));
  }
  // Best-effort cleanup: Chrome's child processes can still be writing into
  // the profile directory just after the parent exits, so a failed rmdir of
  // the temporary directory must not fail a passing smoke test.
  try {
    rmSync(serveDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  } catch {
    // leave the temporary directory for the OS to clean up
  }
}
