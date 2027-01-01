# Accessibility and localization conformance

Engine-repository notes for selagraph/selagraph-rs#150: the accessibility
checks, the PDF/UA-2 tagged output and its measured gaps, the EPUB 3 output,
the XLIFF 2.2 and MessageFormat 2 localization interchange, and the ACR and
localization guide artifacts.

## Automated checks

`selagraph a11y <file> [--target <html|svg|pdf|epub|all>] [--format
text|json|acr]` projects the document and runs the deterministic checks of
`selagraph::a11y`. The checks are an automated subset of WCAG 2.2 Level AA
(and structural checks for PDF/UA-2 and EPUB); they do not replace a manual
evaluation.

| Target | Standard | Checks |
|---|---|---|
| `html` | WCAG 2.2 AA | 3.1.1 Language of Page, 3.1.2 Language of Parts (`dir="rtl"` for `ar`/`fa`/`he`/`ur`), 2.4.2 Page Titled, 2.4.1 Bypass Blocks (`<main>`), 1.3.1 landmarks/tables (caption or `aria-label`, `th[scope]`), 2.4.6 heading order and labels, 1.1.1 `img[alt]`, 4.1.2 labelled navigation landmark, 4.1.1 unique ids, 1.4.3 contrast of the embedded theme palette (4.5:1 for body, muted, link, code and syntax-token colours) |
| `svg` | WCAG 2.2 AA | 1.1.1 accessible name (`role="img"`, `aria-labelledby` to a non-empty `<title>`), 1.3.1 `<desc>`, 3.1.1 `lang`/`xml:lang`, 1.4.3 text fill contrast against the background |
| `pdf` | PDF/UA-2 (structural) | PDF 2.0, `/MarkInfo << /Marked true >>`, balanced marked-content `BDC`/`EMC` with MCIDs, `/StructTreeRoot` with `/StructElem` and `/ParentTree`, `/Lang`, `/DisplayDocTitle true`, XMP `pdfuaid:part` 2 |
| `epub` | EPUB 3 accessibility | `application/epub+zip` container, `dc:language`, `schema:accessMode`, `schema:accessibilityFeature`, `schema:accessibilityHazard`, `schema:accessibilitySummary`, navigation document `epub:type="toc"` |

Exit status is 1 when any check fails, 0 otherwise; `--format json` prints
`{ok, reports}` where each report has `standard`, `target`, `passed`,
`checks` (`criterion`, `name`, `passed`, `detail`) and `measured_gaps`.

### HTML and SVG output

The HTML projection carries `lang` and `dir="rtl"` on every element in scope,
a labelled `<main>` and navigation landmark, table captions and `th[scope]`,
figure `alt` text, localized `<span lang>` runs and the `SG-IO-005` diagnostic
for a media node without alternative text. The SVG projection is accessible
when the document opts in with `output { svg { accessible: true } }`: the root
carries `role="img"`, `aria-labelledby="svg-title svg-desc"` and
`lang`/`xml:lang`, preceded by a non-empty `<title>` and `<desc>`. Without the
directive the SVG bytes are unchanged (the historical output the conformance
suite pins) and the SVG accessibility checks report the missing name,
description and language. The built-in light theme's `--tok-comment` colour
was darkened to meet the 4.5:1 contrast threshold.

### PDF/UA-2 tagged output and measured gaps

The `pdf` projection now writes `%PDF-2.0` and is tagged:

* every laid-out block is a marked-content sequence with an MCID and a
  structure element (`H1`–`H6` for headings, `P` for paragraphs, code blocks
  and table rows), referenced from a `Document` structure element through a
  `/ParentTree`;
* running heads and page numbers are `/Artifact` marked content;
* the catalog carries `/MarkInfo << /Marked true >>`, `/StructTreeRoot`,
  `/Lang`, `/ViewerPreferences << /DisplayDocTitle true >>` and `/Metadata`;
* the XMP packet declares `dc:title`, `dc:language`, the creator tool and
  `<pdfuaid:part>2</pdfuaid:part>`.

The automated report lists the **measured gaps** to full PDF/UA-2
conformance in `measured_gaps`, with the roadmap:

1. Full PDF/UA-2 validation (veraPDF with the PDF/UA-2 profile, Matterhorn)
   is not run in CI; the checks are structural.
2. The standard-14 Type1 fonts are not embedded; PDF/UA requires every font
   used by text to be embedded. Roadmap: embed a subset font program per
   face.
3. Table rows are tagged as paragraphs; per-cell `TH`/`TD` structure and
   header association are not yet marked. Roadmap: mark each cell and emit
   `Table`/`TR`/`TH`/`TD` structure elements.
4. Figure and formula alternative text is not yet attached to structure
   elements. Roadmap: tag figures with `Figure` `/Alt` and formulas with
   `Formula`.
5. `/Artifact` sequences do not yet distinguish pagination subtypes (running
   heads, page numbers).

### EPUB 3 accessibility output

The new `epub` projection target produces a deterministic EPUB 3 package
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
structurally.

## XLIFF 2.2

`selagraph l10n xliff <file> [--src <tag>] [--original <name>]` writes an
XLIFF 2.2 document (`urn:oasis:names:tc:xliff:document:2.2`):

* one `<unit>` per localizable value and locale: every entry of every
  localized map and every non-empty non-message plain text value (slots and
  content);
* a stable unit id derived from the structural path and the locale (e.g.
  `document.title.en`), sanitized to an XML name token, disambiguated
  deterministically on collision; one `<segment>` per unit with id
  `<unit-id>.s1`;
* `<notes>` naming the structural path, the slot (where present) and the
  locale; `<source>` and `<target state="initial">` both start as the text.

`selagraph l10n import <file> <xliff> [--out <graph.json>]` applies the
`<target>` (the `<source>` where no target is present) back into the document:
a localized map gains the locale's entry; a plain text value translated to
another locale becomes a localized map carrying the original text in the
node's locale and the translation in the target locale. Units naming an
unknown path are reported in `unresolved` and make the command exit 1. The
engine API is `selagraph::localization::{export_xliff,
export_xliff_with_options, import_xliff, translation_units, round_trip_xliff}`
and the round trip preserves the unit and segment identifiers.

## MessageFormat 2 (MF2)

`selagraph l10n mf2 <file> --locale <tag>` writes the MF2 bundle of a locale:
localized strings become MF2 patterns (`\`, `{`, `}` escaped); a
`message(plural(…))` becomes `.local`/`.input`, `.match $count` and
`when <category>` variants (`other` as `when *`, `{n}` as `{$count}`); a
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
  the PDF/UA-2 structural check results and the measured gaps with the
  roadmap.
* **Localization guide.** `selagraph l10n guide` prints the generated guide:
  the shipped locales and their direction, the diagnostic catalogue coverage,
  the XLIFF 2.2 conventions and the MF2 message rendering.

## Using the checks in CI

```sh
# (the document opts in to accessible SVG with output { svg { accessible: true } })
selagraph a11y document.sel --target all --format json
selagraph l10n xliff document.sel > document.xliff
selagraph l10n import document.sel document.xliff
selagraph l10n mf2 document.sel --locale fr --diagnostics
```
