// Node tests of the Selagraph browser bundle (selagraph/browser).
//
// The tests load selagraph.wasm (built from selagraph-ffi for
// wasm32-unknown-unknown) through browser.mjs and exercise every verb,
// including the full conformance suite given in memory (R8).

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { TARGETS, loadEngine } from "../browser.mjs";
import { repoRoot, resolveWasm, suiteFiles, workspaceVersion } from "./support.mjs";

const engine = await loadEngine(readFileSync(resolveWasm()));

const MODEL =
  'lml "1.0"\n\nprofile m {\n  projection card { target: "html" }\n  projection data { target: "json" }\n}\n\n' +
  'models M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n' +
  '    attribute note, String { default: "none" }\n  }\n}\n';
const MODEL_SOURCE =
  'use m from "models/m.selm"\n\n~~ Scope\n\ntype: m.sample\nmass: 2.5 µg\n';

test("version is the workspace version", () => {
  assert.equal(engine.version(), workspaceVersion());
  assert.match(engine.version(), /^\d+\.\d+\.\d+$/);
});

test("TARGETS names the projection targets the engine serves", () => {
  for (const target of ["json", "yaml", "xml", "csv", "text", "jsonld", "html", "pdf", "svg"]) {
    assert.ok(TARGETS.includes(target), `${target} is a target`);
  }
});

test("parse and parseJson read a document", () => {
  const source = "~~ Scope\ntype: iso-standard.section.scope\n";
  assert.deepEqual(engine.parse(source), { ok: true });
  const parsed = engine.parseJson(source);
  assert.equal(parsed.ok, true);
  assert.equal(parsed.graph.type, "document");
  assert.ok(JSON.stringify(parsed.graph).includes("iso-standard.section.scope"));
  assert.equal(typeof engine.parse_json, "function");
  assert.deepEqual(engine.parse_json(source), parsed);
});

test("parseJson reports the diagnostics of a broken document", () => {
  const result = engine.parseJson("{\ntype: note\n");
  assert.equal(result.ok, false);
  assert.equal(result.diagnostics[0].code, "SG-Lex-002");
});

test("check evaluates assertions and reports failures", () => {
  assert.deepEqual(engine.check("~~ Scope\ntype: iso-standard.section.scope\n"), {
    ok: true,
    diagnostics: [],
  });
  const failed = engine.check(
    "~~ Scope\ntype: iso-standard.section.scope\n\nassert count(sections) == 0\n"
  );
  assert.equal(failed.ok, false);
  assert.equal(failed.diagnostics[0].code, "SG-Eval-002");
});

test("diagnostics reports parse recovery, static checks and evaluation together", () => {
  assert.deepEqual(engine.diagnostics("~~ Scope\ntype: iso-standard.section.scope\n"), {
    ok: true,
    diagnostics: [],
  });
  const broken = engine.diagnostics("{\ntype: note\n");
  assert.equal(broken.ok, false);
  assert.equal(broken.diagnostics[0].code, "SG-Lex-002");
  const staticError = engine.diagnostics(
    '~~ Scope\ntype: iso-standard.section.scope\n\nValue: = "a" + 1\n'
  );
  assert.equal(staticError.ok, false);
  assert.equal(staticError.diagnostics[0].code, "SG-Type-001");
});

test("evaluate computes the evaluated graph", () => {
  const result = engine.evaluate(
    "~~ Scope\ntype: iso-standard.section.scope\n\nThere are { count(sections) } sections.\n"
  );
  assert.equal(result.ok, true);
  assert.ok(JSON.stringify(result.graph).includes("There are 1 sections."));
});

test("project writes the targets and reports unknown targets", () => {
  const source = "~~ Scope\ntype: iso-standard.section.scope\n";
  const json = engine.project(source, "json");
  assert.equal(json.ok, true);
  assert.ok(json.output.includes("iso-standard.section.scope"));
  const html = engine.project(source, "html");
  assert.equal(html.ok, true);
  assert.ok(html.output.includes("Scope"), html.output);
  const unknown = engine.project(source, "rxl");
  assert.equal(unknown.ok, false);
  assert.equal(unknown.diagnostics[0].code, "SG-Unresolved-006");
});

test("fmt returns the canonical text", () => {
  const result = engine.fmt("~~   Scope\ntype:iso-standard.section.scope\n");
  assert.deepEqual(result, {
    ok: true,
    text: "~~ Scope\ntype: iso-standard.section.scope\n",
  });
});

test("roundTrip reports a lossless canonical round trip", () => {
  const result = engine.roundTrip("~~   Scope\ntype:iso-standard.section.scope\n\nBody.\n");
  assert.deepEqual(result, { ok: true, lossless: true, differences: [] });
  assert.equal(typeof engine.round_trip, "function");
  assert.deepEqual(
    engine.round_trip("~~   Scope\ntype:iso-standard.section.scope\n\nBody.\n"),
    result
  );
  const broken = engine.roundTrip("{\ntype: note\n");
  assert.equal(broken.ok, false);
  assert.equal(broken.diagnostics[0].code, "SG-Lex-002");
});

test("describe and types answer from the built-in vocabulary", () => {
  const description = engine.describe("rice.sample");
  assert.equal(description.ok, true);
  assert.equal(description.description.class, "Sample");
  assert.equal(description.description.model, "rice");
  assert.deepEqual(description.description.slots, ["mass", "moisture", "origin", "tags"]);
  assert.equal(description.description["slot-details"].mass.required, true);

  const types = engine.types();
  assert.deepEqual(types, {
    ok: true,
    types: ["annotation.annotation-section", "annotation.entry", "annotation.hierarchy", "annotation.marker", "annotation.reference", "annotation.registry", "annotation.section", "annotation.text", "annotation.text-block", "cham.annotation", "cham.annotation-section", "cham.book", "cham.frontmatter", "cham.marker", "cham.part", "cham.piece", "cham.reference", "cham.registry", "cham.text-block", "rice.definition", "rice.note", "rice.sample"],
  });

  const documentTypes = engine.types("~~ Scope\ntype: iso-standard.section.scope\n");
  assert.deepEqual(documentTypes, {
    ok: true,
    types: ["iso-standard.section.scope"],
  });
});

test("a document without model declarations has an empty matrix", () => {
  assert.deepEqual(engine.matrix("~~ Scope\n\nBody.\n"), { ok: true, matrix: [] });
});

test("installFiles lets model imports resolve; matrix, describe and materialize run", () => {
  const installed = engine.installFiles({ "models/m.selm": MODEL });
  assert.deepEqual(installed, { ok: true, files: 1 });
  try {
    const matrix = engine.matrix(MODEL_SOURCE);
    assert.deepEqual(matrix, {
      ok: true,
      matrix: [
        { type: "m.sample", model: "m", projection: "card", target: "html" },
        { type: "m.sample", model: "m", projection: "data", target: "json" },
      ],
    });

    const description = engine.describe("m.sample", MODEL_SOURCE);
    assert.equal(description.ok, true);
    assert.equal(description.description.class, "Sample");
    assert.deepEqual(description.description.slots, ["mass", "note"]);
    assert.equal(description.description["slot-details"].mass.required, true);

    const materialized = engine.materialize(MODEL_SOURCE, "json");
    assert.equal(materialized.ok, true);
    assert.equal(materialized.instances.length, 1);
    assert.equal(materialized.instances[0].type, "m.sample");
    assert.ok(materialized.instances[0].text.includes('"note":"none"'));
  } finally {
    assert.deepEqual(engine.installFiles({}), { ok: true, files: 0 });
  }
  const missing = engine.matrix(MODEL_SOURCE);
  assert.equal(missing.ok, false);
  // On the wasm target the filesystem has no metadata: the missing file is
  // SG-IO-001 where the host reports it, SG-IO-002 otherwise.
  assert.match(missing.diagnostics[0].code, /^SG-IO-00[12]$/);
});

test("the conformance suite passes in memory", () => {
  const files = suiteFiles(join(repoRoot, "testsuite"));
  const report = engine.testFiles(files);
  assert.equal(report.ok, true, JSON.stringify(report));
  assert.equal(report.failed, 0, JSON.stringify(report.failures));
  assert.ok(report.passed >= 23, `passed ${report.passed}`);
  assert.equal(typeof engine.test_files, "function");
});
