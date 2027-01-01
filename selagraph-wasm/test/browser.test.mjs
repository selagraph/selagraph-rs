// Node tests of the Selagraph browser bundle (selagraph/browser).
//
// The tests load selagraph.wasm (built from selagraph-ffi for
// wasm32-unknown-unknown) through browser.mjs and exercise every verb,
// including the full conformance suite given in memory (R8).

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { ABI_VERSION, TARGETS, loadEngine } from "../browser.mjs";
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

test("ABI_VERSION is the header macro and the wasm reports the same major", () => {
  const header = readFileSync(
    join(repoRoot, "selagraph-ffi", "include", "selagraph.h"),
    "utf8"
  );
  const match = header.match(/^#define SELAGRAPH_ABI_VERSION (\d+)$/m);
  assert.ok(match, "the header declares SELAGRAPH_ABI_VERSION");
  assert.equal(Number(match[1]), ABI_VERSION);
  assert.equal(engine.abiVersion(), ABI_VERSION);
  assert.equal(engine.abi_version(), ABI_VERSION);
  assert.notEqual(engine.abiVersion(), engine.version());
});

test("TARGETS matches the engine projection target table", () => {
  const expected = [
    "json",
    "yaml",
    "xml",
    "csv",
    "text",
    "jsonld",
    "html",
    "pdf",
    "svg",
    "epub",
    "toml",
    "lml",
    "urn",
    "rdf",
    "mathml",
    "latex",
    "omml",
    "openmath",
    "cml",
    "skos",
    "rxl",
    "niso-sts",
    "jats",
    "dita",
    "s1000d",
    "iirds",
    "aas-json",
    "linkml",
    "shacl",
    "owl",
    "xliff",
    "mermaid",
    "plantuml",
    "gml",
    "ps",
    "png",
  ];
  assert.deepEqual(TARGETS, expected);
  assert.equal(TARGETS.length, 36);
  assert.ok(TARGETS.includes("epub"), "epub is a target");
  assert.ok(TARGETS.includes("png"), "png is a target");
  const source = readFileSync(
    join(repoRoot, "selagraph", "src", "projections.rs"),
    "utf8"
  );
  const table = source.match(
    /pub const TARGETS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/
  );
  assert.ok(table, "the engine's TARGETS table is readable");
  const engineTargets = [...table[1].matchAll(/"([^"]+)"/g)].map((match) => match[1]);
  assert.deepEqual(TARGETS, engineTargets, "the wasm list matches projections.rs");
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
  // A binary target returns the hex of the bytes, never null, and agrees
  // with render byte for byte.
  const epub = engine.project(source, "epub");
  assert.equal(epub.ok, true, JSON.stringify(epub));
  assert.equal(epub.output, null);
  assert.match(epub.output_hex, /^504b0304/, epub.output_hex.slice(0, 8));
  assert.ok(
    Buffer.from(epub.output_hex, "hex")
      .toString("latin1")
      .includes("application/epub+zip"),
    "the EPUB carries its mimetype"
  );
  const renderedEpub = engine.render(source, "epub");
  assert.equal(renderedEpub.ok, true, JSON.stringify(renderedEpub));
  assert.equal(renderedEpub.output, null);
  assert.equal(renderedEpub.output_hex, epub.output_hex);
  const unknown = engine.project(source, "htmk");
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
    types: ["annotation.annotation-section", "annotation.entry", "annotation.hierarchy", "annotation.marker", "annotation.reference", "annotation.registry", "annotation.section", "annotation.text", "annotation.text-block", "cham.annotation", "cham.annotation-section", "cham.book", "cham.frontmatter", "cham.marker", "cham.part", "cham.piece", "cham.reference", "cham.registry", "cham.subordinate", "cham.text-block", "diagram.diagram", "diagram.edge", "diagram.node", "gml.feature", "gml.geometry", "matrix.symbol", "primmel.conformance-test", "primmel.evidence", "primmel.form", "primmel.limit", "primmel.passport", "primmel.process", "primmel.profile", "primmel.requirement", "primmel.state-machine", "primmel.subject", "primmel.verdict", "raster.image", "rice.definition", "rice.note", "rice.sample", "selm.annotation", "selm.assertion", "selm.class", "selm.config", "selm.config-option", "selm.content-model", "selm.data", "selm.evaluation", "selm.function", "selm.meta", "selm.meta-slot", "selm.node", "selm.param", "selm.profile", "selm.profile-block", "selm.projection", "selm.region", "selm.rule", "selm.security", "selm.shorthand", "selm.slot", "selm.surface", "selm.surface-member", "selm.template", "selm.view", "vector.graphic", "vector.path", "vector.shape", "visual.value"],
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
        { type: "m.sample", model: "m", projection: "card", target: "html", served: true },
        { type: "m.sample", model: "m", projection: "data", target: "json", served: true },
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

test("diff reports equal and changed graphs", () => {
  const left = "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n";
  const right = "{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n";
  assert.deepEqual(engine.diff(left, left), { ok: true, equal: true, diff: [] });
  const changed = engine.diff(left, right);
  assert.equal(changed.ok, true);
  assert.equal(changed.equal, false);
  assert.equal(changed.diff[0].kind, "slot-changed");
  assert.equal(changed.diff[0].target, "document.#clause-7");
  assert.equal(changed.diff[0].slot, "obligation");
  assert.equal(changed.diff[0].from, "recommended");
  assert.equal(changed.diff[0].to, "normative");
  const broken = engine.diff(left, "{\ntype: note\n");
  assert.equal(broken.ok, false);
  assert.equal(broken.diagnostics[0].code, "SG-Lex-002");
});

test("merge applies one-sided changes, reports and resolves conflicts", () => {
  const base = "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n";
  const ours = "{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n";
  const theirs = "{\ntype: probe.clause\nid: clause-7\nobligation: may\n}\n";
  const clean = engine.merge(base, ours, base);
  assert.equal(clean.ok, true);
  assert.deepEqual(clean.conflicts, []);
  assert.ok(clean.text.includes("normative"));
  assert.equal(clean.document.content[0].slots.obligation, "normative");

  const conflicted = engine.merge(base, ours, theirs);
  assert.equal(conflicted.ok, false);
  assert.equal(conflicted.diagnostics[0].code, "SG-Diff-002");
  assert.equal(conflicted.conflicts[0].id, "conflict-1");
  assert.equal(conflicted.conflicts[0].ours, "normative");
  assert.equal(conflicted.conflicts[0].theirs, "may");
  assert.equal(conflicted.conflicts[0].resolution, null);

  const resolved = engine.merge(base, ours, theirs, "ours");
  assert.equal(resolved.ok, true);
  assert.equal(resolved.conflicts[0].resolution, "ours");
  assert.ok(resolved.text.includes("normative"));

  const error = engine.merge(base, ours, theirs, "mine");
  assert.equal(error.ok, false);
  assert.match(error.error, /unknown merge policy/);
});

test("review lists annotations and validates states", () => {
  const source =
    "review(name: ISO, date: 20170101) {\n  target: #change-1\n  state: open\n  text: A note.\n}\n";
  const value = engine.review(null, source);
  assert.equal(value.ok, true);
  assert.equal(value.reviews[0].reviewer, "ISO");
  assert.equal(value.reviews[0].date, "20170101");
  assert.equal(value.reviews[0].target, "#change-1");
  assert.equal(value.reviews[0].state, "open");
  assert.equal(value.reviews[0].text, "A note.");

  const invalid =
    "{\ntype: review\nid: review-1\ntarget: #change-1\nstate: pending\ntext: A note.\n}\n";
  const diagnosed = engine.review(null, invalid);
  assert.equal(diagnosed.ok, false);
  assert.equal(diagnosed.diagnostics[0].code, "SG-Diff-003");
  assert.equal(diagnosed.reviews[0].state, "pending");

  const base = "~~ Scope\ntype: iso-standard.section.scope\n";
  const withDiff = engine.review(base, source);
  assert.equal(withDiff.ok, true);
  assert.equal(withDiff.equal, false);
  assert.ok(Array.isArray(withDiff.diff));
  assert.ok(withDiff.diff.length > 0);
});

test("convert imports and projects surfaces", () => {
  const imported = engine.convert("# Title\n\nBody.\n", "markdown");
  assert.equal(imported.ok, true);
  assert.ok(imported.text.length > 0);
  assert.ok(Array.isArray(imported.losses));
  assert.ok(Array.isArray(imported.diagnostics));

  const source = "~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n";
  const projected = engine.convert(source, "sel", "markdown");
  assert.equal(projected.ok, true);
  assert.ok(projected.text.includes("Body"));

  const error = engine.convert(source, "nope");
  assert.equal(error.ok, false);
  assert.match(error.error, /unknown surface/);

  const unsupported = engine.convert(source, "sel", "pandoc-json");
  assert.equal(unsupported.ok, false);
  assert.equal(unsupported.diagnostics[0].code, "SG-Unresolved-006");

  const aas = engine.convert(
    '{"assetAdministrationShells":[],"submodels":[],"conceptDescriptions":[]}',
    "aas-json"
  );
  assert.equal(aas.ok, true);
  assert.ok(aas.text.includes("type: aas.environment"));
  const exportedAas = engine.convert(aas.text, "sel", "aas-json");
  assert.equal(exportedAas.ok, true);
  assert.ok(exportedAas.text.includes("assetAdministrationShells"));

  const jats = engine.convert(source, "sel", "jats");
  assert.equal(jats.ok, true);
  assert.ok(jats.text.includes("<article "));
});

test("render serves theme, highlight, stream, source map and binary output", () => {
  const source =
    '~~ Code\ntype: iso-standard.section.scope\n\n{\ntype: code\nsurface: ruby\n\nputs "Hello"\n}\n';
  const plain = engine.render(source, "json");
  assert.equal(plain.ok, true);
  assert.ok(plain.output.includes("iso-standard.section.scope"));
  assert.deepEqual(plain.losses, []);

  const styled = engine.render(source, "html", { theme: "dark", highlight: true });
  assert.equal(styled.ok, true, JSON.stringify(styled));
  assert.ok(styled.output.includes("<style"));
  assert.ok(styled.output.includes("color-scheme: dark"));
  assert.ok(styled.output.includes("tok-"));

  const streamed = engine.render(source, "html", {
    theme: "dark",
    highlight: true,
    stream: true,
  });
  assert.equal(streamed.ok, true);
  assert.equal(streamed.output, styled.output);
  assert.ok(streamed.chunks.length > 0);
  assert.ok(streamed.chunks.every((chunk) => typeof chunk.event === "string"));

  const mapped = engine.render(source, "html", { source_map: true });
  assert.equal(mapped.ok, true);
  assert.equal(mapped.source_map.target, "html");
  assert.ok(mapped.source_map.entries.length > 0);

  const both = engine.render(source, "html", { stream: true, source_map: true });
  assert.equal(both.ok, false);
  assert.match(both.error, /cannot be combined/);

  const optionError = engine.render(source, "html", { nope: true });
  assert.equal(optionError.ok, false);
  assert.match(optionError.error, /unknown render option/);

  const targetError = engine.render(source, "htmk");
  assert.equal(targetError.ok, false);
  assert.equal(targetError.diagnostics[0].code, "SG-Unresolved-006");

  const pdf = engine.render(source, "pdf");
  assert.equal(pdf.ok, true);
  assert.ok(
    pdf.output.startsWith("%PDF-2.0") ||
      (pdf.output === null && pdf.output_hex.startsWith("25504446")),
    JSON.stringify(pdf)
  );

  const broken = engine.render("{\ntype: note\n", "json", { locale: "fr" });
  assert.equal(broken.ok, false);
  assert.equal(broken.diagnostics[0].code, "SG-Lex-002");
  assert.match(broken.diagnostics[0].message, /accolades/);
});

test("evaluate applies inputs and limits", () => {
  const value = engine.evaluate(
    "~~ Scope\ntype: iso-standard.section.scope\n\nvalue: = name\n",
    { inputs: { name: "World" } }
  );
  assert.equal(value.ok, true, JSON.stringify(value));
  assert.ok(JSON.stringify(value.graph).includes("World"));

  const limited = engine.evaluate(
    "~~ Scope\ntype: iso-standard.section.scope\n\n{ count(sections) }\n",
    { limits: { steps: 1 } }
  );
  assert.equal(limited.ok, false);
  assert.equal(limited.diagnostics[0].code, "SG-Eval-001");

  const bad = engine.evaluate("~~ Scope\ntype: iso-standard.section.scope\n", { nope: true });
  assert.equal(bad.ok, false);
  assert.match(bad.error, /unknown evaluate option/);
});

// The wasm cryptographic backend's fixed deterministic test vector: the
// payload `[{"t":"text","v":"Identical plaintext, identical ciphertext."}]`
// encrypted with password "pas", key name "alice", algorithm aes-256-siv and
// deterministic mode (the same vector the engine's wasm_backend unit tests
// assert, produced by the native enprot backend).
const PROTECTED_VECTOR_PLAINTEXT = "Identical plaintext, identical ciphertext.";
const PROTECTED_VECTOR_PASSPHRASE = "pas";
const PROTECTED_VECTOR_PBKDF = "$argon2$m=65536,p=4,t=3$p9zvmu8mIC/OgqfH1mcq+w==";
const PROTECTED_VECTOR_CIPHERTEXT =
  "PSFbsKUG0Lr7iRDbzzlZwmfnJeUU8jwOzHlaaJedcdnqU7jD7pBVLWSBjERwhXy+YKAKp7YORjGO8CAIWxK/GkpK7nDmpTIsTN+mSU3trQ==";
const PROTECTED_VECTOR_PLAIN_SOURCE = `security.key {
  name: alice
  method: passphrase
  kdf: argon2id
}

{
type: clause
id: clause-1
classification: confidential
security.protected {
  recipients: [alice]
  algorithm: aes-256-siv
  deterministic: true
}

Identical plaintext, identical ciphertext.
}
`;
const PROTECTED_VECTOR_SOURCE = `security.key {
  name: alice
  method: passphrase
  kdf: argon2id
}

{
type: clause
id: clause-1
classification: confidential
security.protected {
  recipients: [alice]
  algorithm: aes-256-siv
  deterministic: true
  protected: true
  key: alice
  extfields: { pbkdf: "${PROTECTED_VECTOR_PBKDF}" }
}
${PROTECTED_VECTOR_CIPHERTEXT}
}
`;
const ML_DSA_SECRET = "selagraph-secret-v1:ml-dsa:" + Buffer.from(Array(32).fill(1)).toString("base64");
const ANCHOR_SOURCE = `security.key {
  name: alice
  method: identity-provider
}

{
type: clause
id: clause-1
classification: confidential

Anchored clause.
}

security.chain-anchor {
  id: anchor-1
  parents: []
  signer: alice
  timestamp: 2026-12-27T10:00:00Z
  payload-hash: "sha3-256:…"
  signature: "ml-dsa:…"
}
`;

test("protect and verifyChain run the cryptographic pipeline on wasm", () => {
  const plain = "~~ Scope\ntype: iso-standard.section.scope\n";
  const protectedPlain = engine.protect(plain);
  assert.equal(protectedPlain.ok, true, JSON.stringify(protectedPlain));
  assert.equal(protectedPlain.classifications.document, "public");
  assert.deepEqual(protectedPlain.anchors, []);
  assert.deepEqual(protectedPlain.muted, {});
  assert.ok(protectedPlain.output.includes("iso-standard.section.scope"));

  const verifiedPlain = engine.verifyChain(plain);
  assert.deepEqual(verifiedPlain, { ok: true, anchors: [] });
  assert.equal(typeof engine.verify_chain, "function");

  // Muting stores the content by address and clears it — no SG-Security-010.
  const muted = "{\ntype: draft-note\nid: note-1\nsecurity.muted: true\n\nMuted.\n}\n";
  const protectedMuted = engine.protect(muted);
  assert.equal(protectedMuted.ok, true, JSON.stringify(protectedMuted));
  const addresses = Object.values(protectedMuted.muted);
  assert.equal(addresses.length, 1, JSON.stringify(protectedMuted.muted));
  assert.match(addresses[0], /^[0-9a-f]{64}$/);
  assert.ok(!protectedMuted.output.includes("Muted."), protectedMuted.output);

  // The protected view encrypts with the key option and reproduces the
  // deterministic native-compatible vector byte for byte.
  const options = {
    view: "protected",
    capabilities: { reader: ["alice"] },
    keys: { alice: PROTECTED_VECTOR_PASSPHRASE },
  };
  const encrypted = engine.render(PROTECTED_VECTOR_PLAIN_SOURCE, "json", options);
  assert.equal(encrypted.ok, true, JSON.stringify(encrypted));
  assert.ok(!encrypted.output.includes(PROTECTED_VECTOR_PLAINTEXT), encrypted.output);
  assert.ok(encrypted.output.includes(PROTECTED_VECTOR_CIPHERTEXT), encrypted.output);
  assert.ok(encrypted.output.includes(PROTECTED_VECTOR_PBKDF), encrypted.output);
  const encryptedAgain = engine.render(PROTECTED_VECTOR_PLAIN_SOURCE, "json", options);
  assert.equal(encryptedAgain.output, encrypted.output, "deterministic encryption repeats");

  // A non-deterministic AES-256-GCM protection draws a random salt and nonce
  // from the host's cryptographic RNG and yields a fresh ciphertext each time.
  const randomOptions = {
    view: "protected",
    capabilities: { reader: ["alice"] },
    keys: { alice: PROTECTED_VECTOR_PASSPHRASE },
  };
  const randomSource = PROTECTED_VECTOR_PLAIN_SOURCE.replace("aes-256-siv", "aes-256-gcm").replace(
    "  deterministic: true\n",
    ""
  );
  const randomFirst = engine.render(randomSource, "json", randomOptions);
  assert.equal(randomFirst.ok, true, JSON.stringify(randomFirst));
  assert.ok(!randomFirst.output.includes(PROTECTED_VECTOR_PLAINTEXT), randomFirst.output);
  assert.ok(randomFirst.output.includes("aes-256-gcm$iv="), randomFirst.output);
  const randomSecond = engine.render(randomSource, "json", randomOptions);
  assert.equal(randomSecond.ok, true, JSON.stringify(randomSecond));
  assert.notEqual(randomSecond.output, randomFirst.output, "random encryption uses a fresh nonce");

  // The full view decrypts for a holder of the reader capability.
  const full = engine.render(PROTECTED_VECTOR_SOURCE, "json", {
    view: "full",
    holder: "alice",
    capabilities: { reader: ["alice"] },
    keys: { alice: PROTECTED_VECTOR_PASSPHRASE },
  });
  assert.equal(full.ok, true, JSON.stringify(full));
  assert.ok(full.output.includes(PROTECTED_VECTOR_PLAINTEXT), full.output);

  const withoutCapability = engine.render(PROTECTED_VECTOR_SOURCE, "json", {
    view: "full",
    holder: "bob",
    keys: { alice: PROTECTED_VECTOR_PASSPHRASE },
  });
  assert.equal(withoutCapability.ok, false, JSON.stringify(withoutCapability));
  assert.equal(withoutCapability.diagnostics[0].code, "SG-Security-006");

  const wrongPassword = engine.render(PROTECTED_VECTOR_SOURCE, "json", {
    view: "full",
    holder: "alice",
    capabilities: { reader: ["alice"] },
    keys: { alice: "not the passphrase" },
  });
  assert.equal(wrongPassword.ok, false, JSON.stringify(wrongPassword));
  assert.equal(wrongPassword.diagnostics[0].code, "SG-Security-011");

  const sanitized = engine.render(PROTECTED_VECTOR_SOURCE, "json", { view: "sanitized" });
  assert.equal(sanitized.ok, true, JSON.stringify(sanitized));
  assert.ok(!sanitized.output.includes(PROTECTED_VECTOR_PLAINTEXT), sanitized.output);
  assert.ok(!sanitized.output.includes(PROTECTED_VECTOR_CIPHERTEXT), sanitized.output);

  const staysProtected = engine.render(PROTECTED_VECTOR_SOURCE, "json", { view: "protected" });
  assert.equal(staysProtected.ok, true, JSON.stringify(staysProtected));
  assert.ok(staysProtected.output.includes(PROTECTED_VECTOR_CIPHERTEXT));
  assert.ok(!staysProtected.output.includes(PROTECTED_VECTOR_PLAINTEXT));

  // A chain anchor is signed by the secret key envelope and verifies with it.
  const signed = engine.protect(ANCHOR_SOURCE, { keys: { alice: ML_DSA_SECRET } });
  assert.equal(signed.ok, true, JSON.stringify(signed));
  assert.equal(signed.anchors.length, 1, JSON.stringify(signed.anchors));
  assert.equal(signed.anchors[0].ok, true, JSON.stringify(signed.anchors[0]));
  const projected = JSON.parse(signed.output);
  const anchor = projected.slots["security.chain-anchor"];
  const signature = anchor.slots.signature;
  const payloadHash = anchor.slots["payload-hash"];
  assert.match(signature, /^ml-dsa:[0-9a-f]{6000,}$/);
  assert.match(payloadHash, /^sha3-256:[0-9a-f]{64}$/);

  const verifiedSource = ANCHOR_SOURCE.replace("sha3-256:…", payloadHash).replace(
    "ml-dsa:…",
    signature
  );
  const verified = engine.verifyChain(verifiedSource, { keys: { alice: ML_DSA_SECRET } });
  assert.equal(verified.ok, true, JSON.stringify(verified));
  assert.equal(verified.anchors.length, 1);
  assert.equal(verified.anchors[0].ok, true);

  const tampered = verifiedSource.replace("Anchored clause.", "Tampered clause.");
  const rejected = engine.verifyChain(tampered, { keys: { alice: ML_DSA_SECRET } });
  assert.equal(rejected.ok, false, JSON.stringify(rejected));
  assert.equal(rejected.diagnostics[0].code, "SG-Security-007");

  const error = engine.protect(plain, { nope: true });
  assert.equal(error.ok, false);
  assert.match(error.error, /unknown protect option/);
});

test("lock resolves model imports in memory", () => {
  assert.deepEqual(engine.installFiles({ "models/m.selm": MODEL }), { ok: true, files: 1 });
  try {
    const result = engine.lock(MODEL_SOURCE);
    assert.equal(result.ok, true, JSON.stringify(result));
    assert.equal(result.entries.m.version, "0.0.0");
    assert.equal(result.entries.m.location, "models/m.selm");
    assert.match(result.entries.m.checksum, /^sha3-256:[0-9a-f]{64}$/);
    assert.ok(result.lock.includes("m:"));
    assert.ok(result.lock.includes("location: models/m.selm"));
  } finally {
    assert.deepEqual(engine.installFiles({}), { ok: true, files: 0 });
  }
  const empty = engine.lock("~~ Scope\ntype: iso-standard.section.scope\n");
  assert.equal(empty.ok, true);
  assert.deepEqual(empty.entries, {});
});

test("canonical LML, profiles and the evaluator boundary are exposed", () => {
  const lml = 'lml "1.0"\n\nclass Sample {\n  attribute name, String\n}\n';
  const imported = engine.importLml(lml);
  assert.equal(imported.ok, true, JSON.stringify(imported));
  assert.equal(imported.fixed_point, true, JSON.stringify(imported));
  assert.equal(imported.coverage.classes, 1);
  assert.equal(typeof engine.import_lml, "function");

  const exported = engine.exportLml("~~ Scope\ntype: iso-standard.section.scope\n");
  assert.equal(exported.ok, true, JSON.stringify(exported));
  assert.equal(exported.fixed_point, true, JSON.stringify(exported));
  assert.ok(exported.output.includes("iso-standard.section.scope"));

  const info = engine.profileInfo("primmel");
  assert.equal(info.ok, true, JSON.stringify(info));
  assert.equal(info.profile.namespace, "primmel");
  assert.equal(info.capabilities.delegated, true);

  const validated = engine.profileValidate(
    'lml "1.0"\n\nselm::Profile {\n  name = "selm"\n  version = "1.0"\n  namespace = "selm"\n  uri = "https://www.selagraph.org/ns/selm#"\n  evaluator = "selagraph"\n  constructs = ["region"]\n}\n'
  );
  assert.equal(validated.ok, true, JSON.stringify(validated));

  const outcome = engine.evaluatorCheck(lml, { query: "check", provider: "external:unconfigured" });
  assert.equal(outcome.results, null);
  assert.ok(["degraded", "error"].includes(outcome.status), JSON.stringify(outcome));
  assert.ok(["SG-Evaluator-001", "SG-Evaluator-002"].includes(outcome.diagnostics[0].code));
});

test("the conformance suite passes in memory", () => {
  const files = suiteFiles(join(repoRoot, "testsuite"));
  const report = engine.testFiles(files);
  assert.equal(report.ok, true, JSON.stringify(report));
  assert.equal(report.failed, 0, JSON.stringify(report.failures));
  assert.ok(report.passed >= 23, `passed ${report.passed}`);
  assert.equal(typeof engine.test_files, "function");
});
