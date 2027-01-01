# Accessibility and localization conformance

Engine-repository notes for selagraph/selagraph-rs#150 and #181: the
accessibility checks, the embedded-font PDF/UA-2 tagged output and its
measured gaps, the EPUB 3 output, the XLIFF 2.2 and MessageFormat 2
localization interchange, the external validation gate, and the ACR and
localization guide artifacts.

## Automated checks

`selagraph a11y <file> [--target <html|svg|pdf|epub|all>] [--format
text|json|acr]` projects the document and runs the deterministic checks of
`selagraph::a11y`. The checks are an automated subset of WCAG 2.2 Level AA
(and structural checks for PDF/UA-2 and EPUB); they do not replace a manual
evaluation or the external validators of the validation gate below.

| Target | Standard | Checks |
|---|---|---|
| `html` | WCAG 2.2 AA | 3.1.1 Language of Page, 3.1.2 Language of Parts (`dir="rtl"` for `ar`/`fa`/`he`/`ur`), 2.4.2 Page Titled, 2.4.1 Bypass Blocks (`<main>`), 1.3.1 landmarks/tables (caption or `aria-label`, `th[scope]`), 2.4.6 heading order and labels, 1.1.1 `img[alt]`, 4.1.2 labelled navigation landmark, 4.1.1 unique ids, 1.4.3 contrast of the embedded theme palette (4.5:1 for body, muted, link, code and syntax-token colours) |
| `svg` | WCAG 2.2 AA | 1.1.1 accessible name (`role="img"`, `aria-labelledby` to a non-empty `<title>`), 1.3.1 `<desc>`, 3.1.1 `lang`/`xml:lang`, 1.4.3 text fill contrast against the background |
| `pdf` | PDF/UA-2 (structural) | PDF 2.0, `/MarkInfo << /Marked true >>`, balanced marked-content `BDC`/`EMC` with MCIDs, `/StructTreeRoot` with `/StructElem` and `/ParentTree`, embedded fonts (`Type 3` glyph programs or `/FontFile*` programs, with `/ToUnicode`), `Table`/`TR`/`TH`/`TD` table structure, `/Alt` on `Figure` and `Formula` elements, `/Lang`, `/DisplayDocTitle true`, XMP `pdfuaid:part` 2, pagination artifact subtypes |
| `epub` | EPUB 3 accessibility | `application/epub+zip` container, `dc:language`, `schema:accessMode`, `schema:accessibilityFeature`, `schema:accessibilityHazard`, `schema:accessibilitySummary`, navigation document `epub:type="toc"`, XHTML namespace and package spine |

Exit status is 1 when any check fails, 0 otherwise; `--format json` prints
`{ok, reports}` where each report has `standard`, `target`, `passed`,
`checks` (`criterion`, `name`, `passed`, `detail`) and `measured_gaps`. The
`measured_gaps` are measured per document from its projection: the baseline
external-validator gap (`PDF_UA_GAPS` / `EPUB_GAPS`) plus every structural
deficiency observed in the output (an unembedded font, a Type 3 font without
`/ToUnicode`, a table without complete `Table`/`TR`/`TH`/`TD` structure, a
`Figure`/`Formula` without `/Alt`, an artifact without a pagination subtype).

### HTML and SVG output

The HTML projection carries `lang` and `dir="rtl"` on every element in scope,
a labelled `<main>` and navigation landmark, table captions and `th[scope]`,
figure `alt` text, localized `<span lang>` runs and the `SG-IO-005` diagnostic
for a media node without alternative text.

#### Accessible SVG default decision (recorded; owner sign-off pending)

The SVG projection is accessible when the document opts in with
`output { svg { accessible: true } }`: the root carries `role="img"`,
`aria-labelledby="svg-title svg-desc"` and `lang`/`xml:lang`, preceded by a
non-empty `<title>` and `<desc>`. Without the directive the SVG bytes are
unchanged (the historical output pinned by two R8 conformance-suite cases:
`ext-projections/projections/007` and `ext-types/formulas.yaml`). The default
is therefore kept opt-in until the owner approves flipping it and the suite
pins the accessible bytes in the same change; the validation gate exercises a
document that opts in (`scripts/fixtures/a11y-demo.sel`) so the accessible SVG
is validated on every run. Flipping the default later means changing the
`svg_accessible` default in `selagraph/src/projections/numbering.rs` and the
two suite cases in `selagraph/testsuite`. The built-in light theme's
`--tok-comment` colour was darkened to meet the 4.5:1 contrast threshold.

### PDF/UA-2 tagged output

The `pdf` projection writes `%PDF-2.0` and is tagged and structured:

* **Embedded fonts.** Each face (the body, heading and code roles and any
  script/locale face a `font` rule selects) is emitted as an embedded Type 3
  font (selagraph/selagraph-rs#181): only the glyphs the laid-out text uses
  are subset, each glyph is a PDF content stream with its advance width
  (`d1`) and vector glyph outline, the encoding dictionary names the subset,
  and a `/ToUnicode` CMap maps every emitted byte code to its Unicode code
  point. The standard-14 family selection remains (`Helvetica`, `Times`,
  `Courier` and their bold/italic variants; the font model still selects the
  face and size), but no non-embedded `BaseFont` is written. The subset
  covers printable ASCII and Latin-1; characters outside Latin-1 are
  emitted as `?` by the literal-string text encoder (a documented gap of the
  text encoder, not of the font embedding).
* **Table structure.** Each table is a `Table` structure element under the
  `Document`; each row is a `TR`; the first `header-rows` rows (one by
  default) have `TH` cells and the remaining rows `TD` cells. The row text
  is drawn one text object per cell (at the same character positions the
  ` | `-joined row occupied) so every cell carries its own `/TH` or `/TD`
  marked-content sequence with its own MCID.
* **Figure and formula alternative text.** A figure is a `Figure` structure
  element whose `/Alt` carries the localized `alt` slot; a formula is a
  `Formula` structure element whose `/Alt` carries the formula text. Captions
  are `Caption` structure elements: a table caption is the first child of
  its `Table` element, and a numbered figure caption is the `Figure` element
  carrying `/Alt`. Outline entries use structure destinations targeting the
  heading structure elements (PDF/UA-2, 8.8).
* **Pagination artifacts.** Running heads and page numbers are
  `/Artifact << /Type /Pagination /Subtype /Header >> BDC … EMC` and
  `/Artifact << /Type /Pagination /Subtype /Footer >> BDC … EMC` artifacts.
* **Document metadata.** The catalog carries `/MarkInfo << /Marked true >>`,
  `/StructTreeRoot`, `/Lang`, `/ViewerPreferences << /DisplayDocTitle true >>`
  and `/Metadata`; the XMP packet declares `dc:title`, `dc:language`, the
  creator tool and `<pdfuaid:part>2</pdfuaid:part>`.

The automated report measures `measured_gaps` per document from the PDF
output. A document whose fonts are all embedded, whose tables carry
`Table`/`TR`/`TH`/`TD`, whose figures and formulas carry `/Alt`, and whose
artifacts are typed reports only the baseline gap: full PDF/UA-2 validation
runs in the external gate (`scripts/a11y-gate.py`, pinned veraPDF 1.30.4 and
its `ua2` profile), not in-process.

### EPUB 3 accessibility output

The `epub` projection target produces a deterministic EPUB 3 package
(stored ZIP entries, fixed 1980 timestamp): `mimetype`, `META-INF/container.xml`,
`EPUB/content.opf`, `EPUB/nav.xhtml` and `EPUB/content.xhtml`. The package
document declares `dc:title`, `dc:language`, `dc:identifier` (from the graph
hash), `dcterms:modified`, `schema:accessMode` (`textual`, plus `visual` when
the document has a figure), `schema:accessModeSufficient`,
`schema:accessibilityFeature` (`structuralNavigation`, `tableOfContents`,
`readingOrder`, plus `alternativeText` where a figure is present),
`schema:accessibilityHazard` `none` and `schema:accessibilitySummary`. The
navigation document carries `epub:type="toc"`; the content document is the
semantic HTML projection made XHTML-well-formed (XHTML namespace, `xml:lang`,
self-closed void elements). `check_epub` verifies these properties
structurally and records the external epubcheck/ACE gap in `measured_gaps`.

## External validation gate

`scripts/a11y-gate.py` is the reproducible accessibility validation gate; the
`.github/workflows/a11y.yml` workflow runs it on pull requests touching the
accessibility/localization code, on `main`, weekly and on demand on the pinned
`ubuntu-22.04` runner with the pinned toolchain (`1.89.0`). It:

1. runs `selagraph a11y <fixture> --target all --format json` and records
   `measured_gaps` per target in `a11y-gate.json`;
2. generates the ACR (`accessibility-acr.md`) and the localization guide
   (`localization-guide.md`), checks they match the committed copies
   ([docs/accessibility-acr.md](accessibility-acr.md),
   [docs/localization-guide.md](localization-guide.md)) and uploads them as
   gate artifacts;
3. validates the projected PDF with **veraPDF 1.30.4** (`--flavour ua2`,
   downloaded from Maven Central, installer SHA-256
   `3365a20890e042ec1b89553e9685b68e1707fcde3f3aa520a581a698f4a6980e`);
4. validates the projected EPUB with **epubcheck 5.4.0**
   (SHA-256 `33350c61038e71dfb3d45a76aed04bf5481e6d5500cb780f6e98db8bbd15a28c`),
   and with DAISY ACE when an `ace` executable is available.

Reproduce locally (Java 21, Python 3 and the built CLI):

```sh
cargo build --release -p selagraph-cli --bin selagraph
# install veraPDF 1.30.4 and epubcheck 5.4.0, then:
python3 scripts/a11y-gate.py \
  --selagraph-bin target/release/selagraph \
  --verapdf-bin /path/to/verapdf/verapdf \
  --epubcheck-jar /path/to/epubcheck-5.4.0/epubcheck.jar \
  --out a11y-gate.json \
  --acr-out docs/accessibility-acr.md \
  --guide-out docs/localization-guide.md
```

The gate exits 1 when an in-process check fails, when veraPDF or epubcheck
reports non-conformance, or when a required validator is missing.

## XLIFF 2.2

`selagraph l10n xliff <file> [--src <tag>] [--original <name>]` writes an
XLIFF 2.2 document (`urn:oasis:names:tc:xliff:document:2.2`):

* one `<unit>` per localizable value and locale: every entry of every
  localized map and every non-empty non-message plain text value (slots and
  content);
* a stable unit id derived from the structural path and the locale (e.g.
  `document.title.en`), sanitized to an XML name token, disambiguated
  deterministically on collision;
* one `<segment>` per sentence or line (ids `<unit-id>.s1`, `<unit-id>.s2`,
  …); sentence boundaries are split outside inline constructs and
  interpolations, and joining the segments reproduces the text byte for byte.
  A single-segment unit keeps the `<unit-id>.s1` id;
* `<notes>` naming the structural path, the slot (where present) and the
  locale, plus `segments=<n>` where a text splits into several segments and
  `inline=<n>` where it carries inline markup;
* inline markup is preserved with XLIFF inline code: an interpolation
  `{ expr }` is an opaque `<ph id="phN" dataRef="{ expr }"/>`; an inline
  construct `{ type: footnote | A note. }` exports its head and closing brace
  as `<ph>` placeholders around the translatable body, so translators edit
  `A note.` while the construct syntax round-trips unchanged;
* `<source>` and `<target state="initial">` both start as the segmented
  inline markup.

`selagraph l10n import <file> <xliff> [--out <graph.json>]` applies the
`<target>` (the `<source>` where no target is present) back into the document:
the segments of a unit are concatenated and inline placeholders are
reconstructed from their `dataRef`; a localized map gains the locale's entry;
a plain text value translated to another locale becomes a localized map
carrying the original text in the node's locale and the translation in the
target locale. Units naming an unknown path are reported in `unresolved` and
make the command exit 1. The engine API is
`selagraph::localization::{export_xliff,
export_xliff_with_options, import_xliff, translation_units, round_trip_xliff,
split_segments, inline_pieces}`
and the round trip preserves the unit, segment and placeholder structure.

## MessageFormat 2 (MF2)

`selagraph l10n mf2 <file> --locale <tag>` writes the MF2 bundle of a locale:
localized strings become MF2 patterns (`\`, `{`, `}` escaped — inline markup
such as `{ type: footnote | … }` and `{ xref(#tab-1) }` therefore stays
literal); a `message(plural(…))` becomes `.local`/`.input`, `.match $count`
and `when <category>` variants (`other` as `when *`, `{n}` as `{$count}`); a
`message(select(…))` becomes `.input`, `.match` and `when <key>` variants; a
selector expression that is not a literal or an identifier is lifted to an
input (`$selector`). `--diagnostics` exports the shipped diagnostic catalogue
of the locale as an MF2 bundle with `{$code}`, `{$path}`, `{$slot}`,
`{$value}` and `{$detail}` placeholders. The engine API is
`selagraph::localization::{mf2_message, mf2_for_locale,
mf2_diagnostic_bundle}`.

## Artifacts

* **Accessibility Conformance Report (ACR).** `selagraph a11y <file>
  --format acr` (or `selagraph::a11y::acr(&reports, title)`) prints a
  VPAT-style Markdown report: a summary per target, the WCAG 2.2 Level AA
  criterion table with the conformance level derived from the automated
  checks (Supports / Partially supports / Does not support / Not evaluated),
  the PDF/UA-2 structural check results, and the measured gaps per target
  with the external validation gate reference. The accessibility gate
  generates the ACR from `scripts/fixtures/a11y-demo.sel`; the committed
  example is [docs/accessibility-acr.md](accessibility-acr.md).
* **Localization guide.** `selagraph l10n guide` prints the generated guide:
  the shipped locales and their direction, the diagnostic catalogue coverage,
  the XLIFF 2.2 conventions (segments, notes, inline placeholders) and the
  MF2 message rendering. The committed copy is
  [docs/localization-guide.md](localization-guide.md), checked against the
  generator by the gate.

## Using the checks in CI

```sh
# (the document opts in to accessible SVG with output { svg { accessible: true } })
selagraph a11y document.sel --target all --format json
selagraph a11y document.sel --target all --format acr
selagraph l10n xliff document.sel > document.xliff
selagraph l10n import document.sel document.xliff
selagraph l10n mf2 document.sel --locale fr --diagnostics
python3 scripts/a11y-gate.py --selagraph-bin target/release/selagraph \
  --verapdf-bin /path/to/verapdf/verapdf \
  --epubcheck-jar /path/to/epubcheck.jar
```
