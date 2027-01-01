# Projections and the R4 visual targets

The projection targets are declared by `selagraph::projections::TARGETS`;
the projection matrix is generated from the projection declarations of the
loaded models (`selagraph matrix`, `selagraph::projections::matrix`). Each
matrix row carries `type`, `model`, `projection`, `target`, an optional
`description`, `served`, and for an unserved target the stable diagnostic
`diagnostic: "SG-Unresolved-006"` with its documented `reason`.

## Visual targets

R4 (*Diagrams and visual*) names the visual model families (diagram,
eikogram, eikopixel, eikomatrix, claricle, ogc-gml) and their targets. The
processor serves:

| Target | Output | Scope |
|---|---|---|
| `svg` | SVG document | document text flow with embedded diagram-model SVG for every diagram node (`Diagram::to_svg`) |
| `pdf` | PDF | document text flow |
| `mermaid`, `plantuml` | diagram source | every diagram node through the diagram model |
| `ps` | PostScript 3 document | every diagram node through the diagram model, one page per diagram; a document with no diagram produces one empty page |
| `png` | PNG image | every diagram node through the diagram model, stacked in one truecolour image; a document with no diagram produces a blank canvas |
| `gml` | GML 3.2 | `gml.feature` nodes |

The `svg` document projection embeds each diagram node's diagram-model SVG
(the `<g class="diagram">` group) rather than writing the diagram source as
paragraph text; `Diagram::to_svg` remains the public per-diagram API
boundary, and `project(<diagram node>, target: mermaid|plantuml)` remains the
expression-level boundary for a single diagram node. The `ps` and `png`
targets carry diagram nodes only: every other node of the document is
reported in the loss report (`loss_report`), and vector.graphic/raster.image
payloads are not rendered by them. The `vector` and `raster` model rows in
the matrix (for example `vector.graphic → ps` and `raster.image → png`)
record the R4 target declarations; a projection of such a document is a lossy
projection whose loss report names the unrendered nodes, and the unserved
targets (`cgm`, `emf`, `wmf`, `apng`, `mng`, `jng`) carry the
`SG-Unresolved-006` diagnostic.

### R4 visual-target amendment (unsupported targets)

The following recognised targets remain unsupported by this processor. A
projection, output directive or `project(<node>, target: …)` for one of them
is the stable diagnostic `SG-Unresolved-006` whose message names the target
and this amendment:

| Target | Stable reason |
|---|---|
| `cgm` | the eikogram vector graphic CGM rendering is not implemented by this processor (R4 visual-target amendment) |
| `emf` | the eikogram vector graphic EMF rendering is not implemented by this processor (R4 visual-target amendment) |
| `wmf` | the eikogram vector graphic WMF rendering is not implemented by this processor (R4 visual-target amendment) |
| `apng` | the eikopixel raster APNG rendering is not implemented by this processor (R4 visual-target amendment) |
| `mng` | the eikopixel raster MNG rendering is not implemented by this processor (R4 visual-target amendment) |
| `jng` | the eikopixel raster JNG rendering is not implemented by this processor (R4 visual-target amendment) |

`ps` and `png` are therefore served; `cgm`, `emf`, `wmf` and the
animated/JPEG-network raster formats `apng`, `mng` and `jng` are the
documented unsupported subset. The matrix rows for those targets carry
`"served": false`, `"diagnostic": "SG-Unresolved-006"` and the reason text.

## Conformance

`selagraph/tests/diagram.rs` covers the visual targets: served targets,
documented unsupported diagnostics and output directives, PNG signature and
dimensions, PostScript structure, deterministic output, document-SVG diagram
embedding, matrix rows with servability, and the diagram-model round trips.
