# Interoperability adapters

Selagraph reads and writes the incumbent publishing and product-data standards
as first-class surfaces (selagraph/selagraph-rs#149). The adapters live in
`selagraph/src/interop/`; every one is reachable from the `selagraph convert`
CLI verb, the `selagraph_convert` C ABI verb and the browser bundle's
`engine.convert`, and every export adapter is also a projection target
(`TARGETS`, `selagraph project` / `render`, `selagraph_render`).

Each adapter returns a **loss report**: a list of `{path, reason}` entries
naming every construct the target format cannot carry. The fidelity of every
adapter is declared mechanically in
`selagraph::interop::adapter_fidelity()` and
`selagraph::interop::round_trip_classes()`; this document explains the
mappings and the reported losses.

## Surfaces

| Surface | Names (`--from`/`--to`) | Root / namespace | Direction |
|---|---|---|---|
| NISO STS | `niso-sts`, `sts`, `iso-sts` | `<standard>` in `http://www.niso.org/schemas/sts/1.2` | import and export |
| JATS 1.4 | `jats`, `jats-1.4` | `<article>` in `http://jats.nlm.nih.gov/ns/archiving/1.4/` | import and export |
| DITA 1.3/2.0 preview | `dita`, `dita-1.3`, `dita-2.0` | `<topic>` in `urn:oasis:names:tc:dita:xsd:topic.xsd:1.3` (or the 2.0 preview namespace); `<map>` in the map namespace | import and export |
| S1000D Issue 6/7 | `s1000d`, `s1000d-6`, `s1000d-7` | `<dmodule>` and `<brex>` in `http://www.s1000d.org/S1000D_6/xml_schema_flat` | import and export |
| iiRDS 1.3/H RDF packages | `iirds`, `iirds-1.3`, `iirds-h`, `iirds-rdf` | Turtle metadata graph with `iirds: <https://iirds.tekom.de/iirds#>` | import and export |
| AAS JSON | `aas-json`, `aas`, `idta-02004`, `idta-02099-1` | IDTA 02099-1 environment JSON (`assetAdministrationShells`, `submodels`, `conceptDescriptions`) | import and export |
| LinkML | `linkml`, `linkml-yaml`, `linkml-schema` | LinkML schema YAML/JSON | import and export |
| SHACL 1.2 | `shacl`, `shacl-1.2`, `shacl-turtle` | SHACL shapes graph in Turtle (`sh: <http://www.w3.org/ns/shacl#>`) | import and export |
| OWL/Turtle | `owl`, `owl-turtle`, `turtle`, `ttl` | OWL 2 ontology in Turtle (`owl: <http://www.w3.org/2002/07/owl#>`) | import and export |
| XLIFF 2.2 | `xliff`, `xliff-2.2`, `xlf` | `<xliff>` in `urn:oasis:names:tc:xliff:document:2.0` | import and export |

Surface inference from the file name accepts compound extensions:
`.jats.xml`, `.niso-sts.xml`/`.sts.xml`, `.dita.xml`/`.ditamap`,
`.s1000d.xml`/`.dmodule.xml`/`.brex.xml`, `.iirds.ttl`, `.aas.json`,
`.linkml.yaml`/`.linkml.yml`, `.shacl.ttl`, `.owl.ttl`, `.xlf`/`.xliff`.
For an ambiguous `.xml`, `.ttl`, `.yaml` or `.json`, the CLI and MCP detect
the surface from the content (`Surface::detect`: XML root element and
namespace, Turtle vocabulary, LinkML keys, AAS JSON shape).

## Fidelity

What survives and what is reported as a loss, per adapter:

### NISO STS (`interop/niso_sts.rs`, `interop/standards_xml.rs`)

- **Survives:** `std-meta` title, designation, docnumber, edition and
  language; `standard-type`, `standard-development-stage` and
  `standard-version` attributes; `body` sections with nesting, identifiers
  and titles (known headings map to the ISO document model and delegate to
  its regions); paragraphs with emphasis, strong, code, cross-references,
  links, footnotes and inline formulas; bullet/ordered lists; tables with
  header rows; figures with path; code (`preformat`); boxed notes; quotes
  with attribution; the `back` `ref-list`; XML escaping and determinism.
- **Reported as loss:** any node type, slot or inline construct with no NISO
  STS element (the node's content is written as paragraphs, the slot path is
  named); code language and code-block titles (no `preformat` attribute);
  metadata fields not in the front matter; unknown XML elements on import.

### JATS 1.4 (`interop/jats.rs`, `interop/standards_xml.rs`)

- **Survives:** front matter (`article-title`, `journal-title`, `article-id`
  by `pub-id-type`, volume, issue, pages, year, abstract); `body` sections
  and blocks as for NISO STS; JATS inline markup (`italic`, `bold`,
  `monospace`, `xref`, `ext-link`, `fn`, `inline-formula`); `back`
  `ref-list`; `article-type` and `dtd-version` (1.4).
- **Reported as loss:** the same classes as NISO STS (unknown node types,
  slots and inline constructs; code language/title; unmapped metadata;
  unknown XML elements on import).

### DITA 1.3/2.0 preview (`interop/dita.rs`)

- **Survives:** topic title, `id`, locale, sections (`<section>` nesting) and
  blocks, DITA inline markup (`b`, `i`, `codeph`, `xref`, `fn`, `image`),
  lists (`ul`/`ol`), tables (`tgroup` with `thead`/`tbody`), figures
  (`image` with `href`), code blocks (`codeblock` with the language in
  `outputclass`), notes (`note` and its `type`), quotes (`lq`); a DITA map
  with its title and `topicref`s (as typed `dita.topicref` nodes carrying
  `href` and `navtitle`); `dita-version`/`dita-kind` metadata.
- **Reported as loss:** slots and node types with no DITA element (a note
  title, quote attribution/source/locality, a bibliographic item written as
  a paragraph, unknown nodes as paragraphs); a document declaring a DITA
  version other than 1.3 is written as DITA 1.3 syntax with a loss note
  (2.0 preview differences are not distinguished in the output).

### S1000D Issue 6/7 (`interop/s1000d.rs`)

- **Survives (data module):** `dmCode` attributes, language/country, issue
  number/in-work, `issueDate` year, `techName` title, `description`/
  `levelledPara` section nesting, `para`, lists (`randomList` /
  `sequentialList`), tables with header rows, figures with
  `graphic/@infoEntityIdent`, `verbatim`, notes/warnings.
- **Survives (BREX):** `structureObjectRule` (`structureObjectRuleId`,
  `objectPath`, `allowedObjectFlag`, `objectUse`) and `objectUseRule`
  (`objectUseRuleId`, `objectDescription`) rules as typed
  `s1000d.brex-rule` nodes; a document carrying those nodes (or the
  `s1000d-kind: brex` metadata) exports as `<brex>`.
- **Reported as loss:** section identifiers and locales (`levelledPara`
  carries neither), code language and code-block titles, figure alternative
  text, quote attributions and bibliographic items (paragraphs), any node
  type or slot with no S1000D element; the BREX `identAndStatusSection`
  metadata beyond the title is read into the document metadata and reported
  on import.

### iiRDS 1.3/H RDF packages (`interop/iirds.rs`)

- **Survives:** the package's Turtle RDF metadata graph — `iirds:Package`
  IRI, `iirds:coreMetadata` title (with language tag) and identifier
  (`iirds:Identifier`/`identifierValue`), `iirds:Document` and `iirds:Topic`
  resources with IRIs, titles and language tags, identifiers, topic document
  types, content lifecycle status, `iirds:has-topic` nesting and
  `iirds:relates-to-information-unit` relations.
- **Reported as loss:** the package container (the zip archive, its
  `mimetype` entry and binary content renditions) is not read or written —
  the surface is the RDF metadata graph (Turtle); RDF predicates and
  subjects outside the mapping; for a generic Selagraph document, body
  paragraphs and non-section blocks are reported per node while the document
  title, section titles, identifiers and topic hierarchy become the package
  metadata.

### AAS JSON (`interop/aas.rs`)

- **Survives:** an IDTA 02099-1 environment — shells (`id`, `idShort`,
  `assetInformation` asset kind/global asset id, submodel references),
  submodels (`id`, `idShort`, `kind`, `semanticId`, `submodelElements`),
  submodel elements of the IDTA 02004 metamodel (`Property`,
  `MultiLanguageProperty`, `SubmodelElementCollection`,
  `SubmodelElementList`, `Range`, `ReferenceElement`, `File`, `Blob`,
  `Operation`, `Entity`, `RelationshipElement`,
  `AnnotatedRelationshipElement`, `BasicEventElement`, `Capability`) with
  their `idShort`, category, semantic id, value type, scalar value,
  multi-language values, nested values, range bounds, content type and file
  value, and concept descriptions with embedded IEC 61360 data
  specifications (`preferredName`, `shortName`, `definition`, `dataType`,
  `unit`, value list/id). JSON fields the mapping does not name are carried
  **opaquely** in `extra-*` slots and restored on export so the round trip
  preserves them; opaque fields are not interpreted as typed slots.
- **Reported as loss:** converting a generic Selagraph document to AAS —
  sections become `SubmodelElementCollection`, paragraphs become string
  `Property`, tables/code/quotes/admonitions/lists/bibliographic items are
  flattened with a loss entry per construct, a figure becomes `File` with
  its title/alt reported, a sanitized `idShort` that changed is reported,
  and inline constructs are flattened to text; unknown `aas.*` nodes and
  unmapped slots in an `aas.environment` document are reported.

### LinkML (`interop/linkml.rs`)

- **Survives:** LinkML schema YAML/JSON — `id`, `name`, `title`,
  `description`, `default_prefix`, `default_range`, `imports`, `prefixes`,
  `classes` (`description`, `is_a`, `abstract`, `slots`, `slot_usage`,
  `attributes`), `slots` (`range`, `description`, `required`,
  `multivalued`, `identifier`, `pattern`, `minimum_value`, `maximum_value`,
  `minimum_cardinality`, `maximum_cardinality`, `title`, `base`, `uri`,
  `notes`, `comments`), `enums` with `permissible_values`, and `types`.
  A generic model graph exports its loaded model classes, slots (as
  attributes with LinkML ranges, required, multivalued, description,
  pattern and bounds), enums and prefixes.
- **Reported as loss:** LinkML schema keys with no `linkml.*` slot (rules,
  subsets, annotations, synthetic keys); for a generated schema, instance
  content at `document`, and derived slots, enumerated slot values,
  constants, field mappings and named instances at their path.

### SHACL 1.2 (`interop/shacl.rs`)

- **Survives:** prefixes; `sh:NodeShape` resources (IRI, `sh:targetClass`,
  `sh:targetObjectsOf`, `sh:targetSubjectsOf`, `sh:name`, `sh:description`,
  `sh:severity`); `sh:property` shapes (`sh:path`, `sh:name`,
  `sh:description`, `sh:datatype`, `sh:class`, `sh:nodeKind`,
  `sh:minCount`, `sh:maxCount`, `sh:pattern`, `sh:in` as an RDF list).
  A generic model graph exports one node shape per type (from loaded model
  classes, else from the types and slots the graph uses) with property
  shapes carrying datatypes/classes, required (`minCount 1`), single
  cardinality (`maxCount 1`), patterns and enumerated values.
- **Reported as loss:** SHACL predicates outside the mapped node/property
  constraints on import and export (`sh:or`, `sh:and`, `sh:node`,
  `sh:sparql`, …); for a generated shapes graph, instance content at
  `document`, and derived slots, constants, named instances and non-scalar
  slot types at their path.

### OWL/Turtle (`interop/owl.rs`)

- **Survives:** prefixes, ontology IRI, classes (IRI, `rdfs:label`,
  `rdfs:comment`, `rdfs:subClassOf`, `owl:equivalentClass`), object,
  datatype and annotation properties (IRI, label, comment, domain, range,
  superproperty, inverse), named individuals (IRI, type, label). A generic
  model graph exports its model classes and slots as `owl:Class` with
  `owl:ObjectProperty`/`owl:DatatypeProperty`, `rdfs:domain`, `rdfs:range`
  and labels.
- **Reported as loss:** OWL triples whose subject or predicate has no
  `owl.*` slot; for a generated ontology, instance content at `document`,
  and derived slots, enumerated values, required/collection cardinalities,
  patterns and named instances at their path.

### XLIFF 2.2 (`interop/xliff.rs`)

- **Survives:** an `xliff.document` — `version`, `srcLang`, `trgLang`,
  files, and units (identifier, name, `file`, `source`, `target`) in order;
  a round trip of an `xliff.document` is lossless.
- **Reported as loss:** XLIFF unit inline markup (`ph`/`pc`/`mr`/…),
  multiple segments per unit (joined), `notes`/`originalData`/`skeleton`;
  exporting a generic document flattens its section and block structure
  into translation units named by source path (reported at `document`),
  with inline constructs, block metadata and unsupported nodes reported at
  their path.

## Round-trip classes

`selagraph::interop::round_trip_classes()` lists the declared classes per
surface (Extension 2, *Declared classes per surface*) and
`selagraph::interop::adapter_fidelity()` lists each adapter's import, export
and round-trip notes with the loss it names. `round_trip(document, surface)`
projects, reads the projection back and reports every graph difference
together with the adapter's losses.

Full round-trip fidelity is **not** claimed where the format is lossy: for
example the iiRDS zip container, DITA 2.0 preview syntax, S1000D section
identifiers and code language, generic-document AAS/LinkML/SHACL/OWL/XLIFF
exports, and every unmapped node type, slot or inline construct are reported
in the loss report (and appear as differences of a round trip). Only
`xliff.document` and the mapped AAS environment claim lossless round trips;
the other import/export pairs carry the loss entries listed above.

## Command line, C ABI and browser

```sh
# import an external format to Selagraph
selagraph convert sample.jats.xml --to sel

# export a Selagraph document (surface inferred or named)
selagraph convert doc.sel --to niso-sts --out doc.sts.xml
selagraph convert doc.sel --to aas-json --out doc.aas.json

# every adapter is a projection target too
selagraph project doc.sel --target xliff
selagraph render doc.sel --target jats
```

`selagraph_convert(source, from_surface, to_surface)` in the C ABI returns
`{"ok":true,"text":"…","losses":[{"path","reason"}],"diagnostics":[…]}` and
names the same surfaces; `selagraph_render(source, target, options)` and
`selagraph_project(source, target)` accept the new targets. The browser
bundle (`selagraph-wasm/browser.mjs`) exposes `engine.convert`,
`engine.project`, `engine.render` and the extended `TARGETS` list (34 targets,
including the binary `epub`) over the same C ABI. `project` and `render`
return one output shape: text projections carry `output`; a binary target
(`epub`) carries `output: null` with `output_hex` (the lowercase hex of the
bytes), so the TypeScript and browser runtimes reach binary projections
through both verbs without a `render` workaround.

## Fixtures and tests

- Fixtures: `selagraph/tests/fixtures/interop/` — `sample.niso-sts.xml`,
  `sample.jats.xml`, `sample.dita.xml`, `sample.dita-map.xml`,
  `sample.s1000d.xml`, `sample.brex.xml`, `sample.iirds.ttl`,
  `sample.aas.json`, `rice.linkml.yaml`, `sample.shacl.ttl`,
  `sample.owl.ttl`, `sample.xliff`.
- Engine tests: `selagraph/tests/interop_adapters.rs` (import, export,
  format shape, losses, round trip, target and fidelity coverage) and CLI,
  C ABI and wasm tests for the new surfaces and targets.
- The pinned conformance suite is unchanged; the adapters are covered by the
  engine tests above.
