# Selagraph performance report

Generated at 2027-01-01T09:09:53+00:00 from commit `17abf4c43f42b4a0361f93361d253c8b3b848f74` (branch `feat/followup-engine-ops`).

## Hardware and toolchain

| Item | Value |
|---|---|
| CPU | Apple M1 Max |
| Logical cores | 10 |
| Memory | 64.0 GiB |
| System | Darwin 23.1.0 (arm64) |
| Runner | local |
| rustc | rustc 1.94.0 (4a4ef493e 2026-03-02) |
| cargo | cargo 1.94.0 (85eff7c80 2026-01-15) |
| selagraph | selagraph 0.0.21 |

## Methodology

Measurements come from the release build of the `selagraph/examples/bench_report.rs` kernel, one process per mode. Each operation warms up once and then runs until at least 10 ms of samples (or 20 iterations) are collected; the report gives the mean, median and minimum nanoseconds of one operation over the 21 syntax-v2 samples and the reference document `rice.sel` (22 documents). Peak memory is the maximum resident set size (`ru_maxrss`) of the mode process, recorded by the driver. The LSP request latencies are measured over JSON-RPC against the real `selagraph lsp` process with the `templating.sel` sample open. Reproduce the baseline comparison with `python3 scripts/bench-report.py --baseline benchmarks/report.json --threshold 1.5 --enforce`.

The regression threshold is `1.5x` on the mean of a measurement whose baseline mean is at least 10.000 us; measurements under that floor are noise on shared runners and are ignored.

## Memory

| Mode | Peak RSS | Wall time |
|---|---|---|
| parse | 90.7 MiB | 10.39 s |
| evaluate | 48.0 MiB | 5.40 s |
| project | 47.4 MiB | 4.50 s |
| lsp | 103.7 MiB | 15.58 s |
| lsp-rpc | 13.7 MiB | - |

## Parse

| Document | Bytes | Iterations | Mean | Median | Min |
|---|---:|---:|---:|---:|---:|
| annotation | 156 | 11 | 908.167 us | 816.250 us | 587.083 us |
| collection | 450 | 9 | 1.161 ms | 910.833 us | 814.625 us |
| data | 446 | 9 | 1.387 ms | 1.160 ms | 831.250 us |
| data-structures | 438 | 7 | 1.650 ms | 1.200 ms | 898.333 us |
| diagram | 206 | 5 | 2.073 ms | 2.086 ms | 982.042 us |
| fill-in | 558 | 3 | 19.023 ms | 6.505 ms | 1.716 ms |
| formula | 332 | 3 | 3.390 ms | 3.916 ms | 1.005 ms |
| governance | 298 | 3 | 4.146 ms | 3.616 ms | 1.986 ms |
| index | 396 | 3 | 78.668 ms | 24.128 ms | 2.534 ms |
| introspection | 416 | 3 | 50.955 ms | 9.985 ms | 2.157 ms |
| nesting | 382 | 3 | 10.088 ms | 8.305 ms | 843.292 us |
| notebook | 527 | 3 | 87.015 ms | 20.695 ms | 1.707 ms |
| pseudocode | 451 | 3 | 8.787 ms | 2.146 ms | 1.318 ms |
| quantities | 513 | 3 | 62.882 ms | 1.096 ms | 803.583 us |
| relations | 749 | 6 | 1.915 ms | 2.161 ms | 1.493 ms |
| repeats | 349 | 10 | 1.068 ms | 957.792 us | 723.292 us |
| rice | 40820 | 3 | 1.518 s | 1.568 s | 1.302 s |
| security | 489 | 3 | 43.436 ms | 45.899 ms | 28.922 ms |
| template | 275 | 3 | 19.501 ms | 17.878 ms | 6.777 ms |
| templating | 639 | 3 | 55.285 ms | 54.641 ms | 51.524 ms |
| transforms | 375 | 3 | 49.396 ms | 44.683 ms | 44.133 ms |
| translation | 345 | 3 | 48.339 ms | 46.704 ms | 32.290 ms |

## Evaluate

| Document | Bytes | Iterations | Mean | Median | Min |
|---|---:|---:|---:|---:|---:|
| annotation | 156 | 20 | 205.889 us | 35.667 us | 35.000 us |
| collection | 450 | 20 | 25.073 us | 25.042 us | 24.750 us |
| data | 446 | 20 | 27.273 us | 27.042 us | 26.667 us |
| data-structures | 438 | 20 | 48.471 us | 48.209 us | 47.958 us |
| diagram | 206 | 20 | 11.165 us | 11.125 us | 10.792 us |
| fill-in | 558 | 3 | 122.833 us | 121.625 us | 120.833 us |
| formula | 332 | 20 | 12.688 us | 12.542 us | 12.333 us |
| governance | 298 | 20 | 25.146 us | 25.000 us | 24.708 us |
| index | 396 | 4 | 6.631 ms | 6.150 ms | 31.708 us |
| introspection | 416 | 20 | 25.942 us | 25.459 us | 25.042 us |
| nesting | 382 | 20 | 113.167 us | 24.666 us | 23.333 us |
| notebook | 527 | 20 | 154.527 us | 121.500 us | 40.292 us |
| pseudocode | 451 | 20 | 21.806 us | 22.000 us | 20.834 us |
| quantities | 513 | 20 | 2.827 us | 2.750 us | 2.625 us |
| relations | 749 | 20 | 105.246 us | 63.209 us | 62.416 us |
| repeats | 349 | 20 | 61.275 us | 59.334 us | 58.584 us |
| rice | 40820 | 3 | 518.206 ms | 590.520 ms | 334.325 ms |
| security | 489 | 20 | 28.502 us | 28.375 us | 28.208 us |
| template | 275 | 20 | 22.923 us | 22.834 us | 22.708 us |
| templating | 639 | 20 | 81.958 us | 81.875 us | 81.125 us |
| transforms | 375 | 20 | 20.065 us | 20.000 us | 19.625 us |
| translation | 345 | 20 | 53.256 us | 53.041 us | 52.500 us |

## Project

| Document | Target | Bytes | Iterations | Mean | Median | Min |
|---|---|---:|---:|---:|---:|---:|
| rice | aas-json | - | 3 | 27.704 ms | 18.551 ms | 1.581 ms |
| rice | cml | - | 3 | 6.848 ms | 7.956 ms | 357.000 us |
| rice | csv | - | 3 | 42.687 ms | 45.868 ms | 32.529 ms |
| rice | dita | - | 10 | 1.007 ms | 992.375 us | 977.916 us |
| rice | epub | - | 3 | 27.902 ms | 3.734 ms | 3.676 ms |
| rice | gml | - | 11 | 4.742 ms | 299.541 us | 294.291 us |
| rice | html | - | 3 | 4.520 ms | 1.746 ms | 1.737 ms |
| rice | iirds | - | 9 | 1.244 ms | 1.245 ms | 1.212 ms |
| rice | jats | - | 8 | 1.293 ms | 1.069 ms | 916.125 us |
| rice | json | - | 7 | 1.478 ms | 686.375 us | 662.541 us |
| rice | jsonld | - | 3 | 37.176 ms | 4.482 ms | 842.375 us |
| rice | latex | - | 16 | 741.458 us | 411.916 us | 320.166 us |
| rice | linkml | - | 13 | 1.963 ms | 593.375 us | 586.458 us |
| rice | lml | - | 5 | 4.220 ms | 866.167 us | 836.833 us |
| rice | mathml | - | 7 | 4.081 ms | 319.750 us | 314.042 us |
| rice | mermaid | - | 15 | 742.803 us | 491.208 us | 426.834 us |
| rice | niso-sts | - | 3 | 4.426 ms | 1.092 ms | 1.012 ms |
| rice | omml | - | 3 | 5.432 ms | 418.750 us | 415.792 us |
| rice | openmath | - | 6 | 4.659 ms | 478.250 us | 404.625 us |
| rice | owl | - | 3 | 11.168 ms | 1.102 ms | 1.062 ms |
| rice | pdf | - | 3 | 35.308 ms | 31.170 ms | 5.995 ms |
| rice | plantuml | - | 20 | 335.502 us | 334.708 us | 331.417 us |
| rice | rdf | - | 3 | 31.411 ms | 27.764 ms | 1.542 ms |
| rice | rxl | - | 3 | 10.840 ms | 417.458 us | 395.542 us |
| rice | s1000d | - | 10 | 1.004 ms | 1.009 ms | 972.000 us |
| rice | shacl | - | 3 | 10.206 ms | 3.160 ms | 1.452 ms |
| rice | skos | - | 7 | 1.552 ms | 376.041 us | 370.792 us |
| rice | svg | - | 5 | 12.966 ms | 1.398 ms | 1.380 ms |
| rice | text | - | 7 | 2.457 ms | 1.455 ms | 1.413 ms |
| rice | toml | - | 3 | 28.618 ms | 40.287 ms | 1.147 ms |
| rice | urn | - | 20 | 500.019 us | 404.959 us | 386.417 us |
| rice | xliff | - | 13 | 810.561 us | 798.000 us | 777.708 us |
| rice | xml | - | 3 | 14.997 ms | 10.239 ms | 8.018 ms |
| rice | yaml | - | 3 | 42.028 ms | 1.852 ms | 1.727 ms |
| templating | aas-json | - | 20 | 40.475 us | 40.375 us | 39.917 us |
| templating | cml | - | 20 | 24.383 us | 24.334 us | 23.833 us |
| templating | csv | - | 20 | 50.548 us | 41.333 us | 38.333 us |
| templating | dita | - | 20 | 42.419 us | 32.167 us | 31.333 us |
| templating | epub | - | 20 | 181.754 us | 178.500 us | 143.208 us |
| templating | gml | - | 20 | 23.602 us | 23.500 us | 23.334 us |
| templating | html | - | 20 | 129.071 us | 107.708 us | 57.583 us |
| templating | iirds | - | 20 | 37.612 us | 37.416 us | 36.958 us |
| templating | jats | - | 20 | 110.704 us | 87.792 us | 32.000 us |
| templating | json | - | 20 | 38.537 us | 32.250 us | 31.458 us |
| templating | jsonld | - | 20 | 118.129 us | 119.792 us | 36.959 us |
| templating | latex | - | 20 | 23.939 us | 23.917 us | 23.500 us |
| templating | linkml | - | 20 | 53.310 us | 53.083 us | 52.542 us |
| templating | lml | - | 20 | 35.496 us | 35.542 us | 33.500 us |
| templating | mathml | - | 20 | 24.100 us | 24.041 us | 23.750 us |
| templating | mermaid | - | 20 | 25.463 us | 25.167 us | 24.708 us |
| templating | niso-sts | - | 20 | 93.202 us | 88.375 us | 49.792 us |
| templating | omml | - | 20 | 24.002 us | 23.875 us | 23.625 us |
| templating | openmath | - | 20 | 23.748 us | 23.708 us | 23.458 us |
| templating | owl | - | 20 | 86.625 us | 85.875 us | 84.708 us |
| templating | pdf | - | 20 | 113.240 us | 111.833 us | 109.959 us |
| templating | plantuml | - | 20 | 24.742 us | 24.750 us | 24.375 us |
| templating | rdf | - | 20 | 55.196 us | 55.042 us | 54.125 us |
| templating | rxl | - | 20 | 24.004 us | 24.000 us | 23.541 us |
| templating | s1000d | - | 20 | 37.400 us | 37.125 us | 36.833 us |
| templating | shacl | - | 20 | 84.896 us | 84.250 us | 82.959 us |
| templating | skos | - | 20 | 25.942 us | 25.917 us | 25.333 us |
| templating | svg | - | 20 | 34.288 us | 33.959 us | 33.584 us |
| templating | text | - | 20 | 57.446 us | 46.875 us | 41.083 us |
| templating | toml | - | 20 | 89.162 us | 73.458 us | 47.041 us |
| templating | urn | - | 20 | 24.000 us | 24.000 us | 23.500 us |
| templating | xliff | - | 5 | 3.790 ms | 29.625 us | 28.625 us |
| templating | xml | - | 20 | 84.419 us | 56.917 us | 37.333 us |
| templating | yaml | - | 20 | 81.850 us | 67.334 us | 64.208 us |

## Language server (format and diagnose)

| Document | Operation | Bytes | Iterations | Mean | Median | Min |
|---|---|---:|---:|---:|---:|---:|
| annotation | diagnose | 156 | 7 | 1.673 ms | 1.774 ms | 911.459 us |
| annotation | format | 156 | 3 | 6.154 ms | 4.294 ms | 1.318 ms |
| collection | diagnose | 450 | 6 | 1.679 ms | 1.696 ms | 1.377 ms |
| collection | format | 450 | 6 | 1.829 ms | 1.789 ms | 1.099 ms |
| data-structures | diagnose | 438 | 7 | 1.678 ms | 1.555 ms | 954.333 us |
| data-structures | format | 438 | 3 | 5.724 ms | 6.381 ms | 3.609 ms |
| data | diagnose | 446 | 3 | 65.262 ms | 77.960 ms | 1.505 ms |
| data | format | 446 | 4 | 76.223 ms | 2.140 ms | 1.925 ms |
| diagram | diagnose | 206 | 4 | 3.061 ms | 3.588 ms | 1.415 ms |
| diagram | format | 206 | 8 | 1.301 ms | 1.154 ms | 939.291 us |
| fill-in | diagnose | 558 | 6 | 1.732 ms | 1.585 ms | 1.274 ms |
| fill-in | format | 558 | 6 | 1.766 ms | 1.678 ms | 1.133 ms |
| formula | diagnose | 332 | 8 | 1.299 ms | 1.081 ms | 922.417 us |
| formula | format | 332 | 3 | 4.676 ms | 5.325 ms | 2.463 ms |
| governance | diagnose | 298 | 3 | 123.557 ms | 1.711 ms | 1.571 ms |
| governance | format | 298 | 9 | 1.313 ms | 1.376 ms | 858.250 us |
| index | diagnose | 396 | 4 | 3.224 ms | 3.840 ms | 1.762 ms |
| index | format | 396 | 5 | 6.814 ms | 1.560 ms | 902.125 us |
| introspection | diagnose | 416 | 9 | 1.212 ms | 1.298 ms | 909.959 us |
| introspection | format | 416 | 7 | 1.489 ms | 1.190 ms | 837.292 us |
| nesting | diagnose | 382 | 7 | 1.688 ms | 1.087 ms | 1.009 ms |
| nesting | format | 382 | 3 | 4.885 ms | 2.383 ms | 1.636 ms |
| notebook | diagnose | 527 | 3 | 3.819 ms | 3.870 ms | 3.050 ms |
| notebook | format | 527 | 3 | 148.082 ms | 112.628 ms | 92.751 ms |
| pseudocode | diagnose | 451 | 4 | 2.744 ms | 2.416 ms | 1.353 ms |
| pseudocode | format | 451 | 4 | 2.544 ms | 2.986 ms | 1.086 ms |
| quantities | diagnose | 513 | 6 | 1.816 ms | 1.901 ms | 1.122 ms |
| quantities | format | 513 | 4 | 2.570 ms | 2.963 ms | 1.309 ms |
| relations | diagnose | 749 | 3 | 80.722 ms | 55.867 ms | 7.906 ms |
| relations | format | 749 | 4 | 18.925 ms | 3.954 ms | 2.614 ms |
| repeats | diagnose | 349 | 3 | 21.173 ms | 6.314 ms | 5.282 ms |
| repeats | format | 349 | 3 | 73.584 ms | 29.617 ms | 26.686 ms |
| rice | diagnose | 40820 | 3 | 1.163 s | 1.068 s | 624.348 ms |
| rice | format | 40820 | 3 | 1.631 s | 1.545 s | 1.115 s |
| security | diagnose | 489 | 3 | 5.313 ms | 5.673 ms | 3.859 ms |
| security | format | 489 | 3 | 23.205 ms | 23.362 ms | 2.842 ms |
| template | diagnose | 275 | 12 | 870.486 us | 647.292 us | 543.292 us |
| template | format | 275 | 7 | 1.467 ms | 1.398 ms | 758.667 us |
| templating | diagnose | 639 | 4 | 6.937 ms | 3.293 ms | 1.117 ms |
| templating | format | 639 | 4 | 2.726 ms | 3.234 ms | 1.931 ms |
| transforms | diagnose | 375 | 5 | 2.102 ms | 1.865 ms | 1.424 ms |
| transforms | format | 375 | 3 | 4.648 ms | 1.764 ms | 980.583 us |
| translation | diagnose | 345 | 4 | 3.069 ms | 2.672 ms | 1.342 ms |
| translation | format | 345 | 6 | 1.718 ms | 1.878 ms | 1.132 ms |

## Language server request round-trips

Document: `testsuite/samples/templating.sel`

| Request | Method | Iterations | Mean | Median | Min |
|---|---|---:|---:|---:|---:|
| completion | `textDocument/completion` | 3 | 21.7 us | 22.9 us | 17.5 us |
| definition | `textDocument/definition` | 3 | 34.9 us | 29.3 us | 18.8 us |
| documentLink | `textDocument/documentLink` | 3 | 112.3 us | 122.9 us | 54.3 us |
| documentSymbol | `textDocument/documentSymbol` | 3 | 73.7 us | 29.3 us | 21.7 us |
| hover | `textDocument/hover` | 3 | 87.8 us | 79.2 us | 59.6 us |
| inlayHint | `textDocument/inlayHint` | 3 | 53.4 us | 32.0 us | 23.0 us |
| references | `textDocument/references` | 3 | 4458.9 us | 3045.0 us | 2667.6 us |
| semanticTokens | `textDocument/semanticTokens/full` | 3 | 72.0 us | 76.2 us | 51.5 us |
| workspaceSymbol | `workspace/symbol` | 3 | 3311.9 us | 3620.5 us | 2258.3 us |

## Incumbent toolchain comparison

Each toolchain is measured end-to-end: the process is spawned for every iteration and its wall-clock time and peak resident set size (`ru_maxrss`) are recorded. Selagraph runs its release CLI over `testsuite/samples/rice.sel` (the ISO-style reference document); the incumbents render the equivalent AsciiDoc produced by `selagraph convert --to asciidoc`. Asciidoctor runs `-b html5 -o /dev/null`; Metanorma runs `compile -t iso -x html` when available. The comparison measures the whole command, so startup time is included for both sides.

| Toolchain | Operation | Iterations | Mean | Median | Min | Peak RSS |
|---|---|---:|---:|---:|---:|---:|
| selagraph selagraph 0.0.21 | parse | 3 | 1568.28 ms | 1620.10 ms | 1415.30 ms | 31.8 MiB |
| selagraph selagraph 0.0.21 | evaluate | 3 | 1371.91 ms | 1620.58 ms | 838.88 ms | 36.6 MiB |
| selagraph selagraph 0.0.21 | project-html | 3 | 2331.31 ms | 2117.44 ms | 2066.46 ms | 37.9 MiB |
| asciidoctor Asciidoctor 2.0.26 [https://asciidoctor.org] | html5 | 3 | 5624.66 ms | 5327.08 ms | 4202.52 ms | 28.7 MiB |

## History

| Generated at | Commit | CPU | Parse total | Project total | Peak RSS (parse) |
|---|---|---|---:|---:|---:|
| 2027-01-01T09:08:57+00:00 | `17abf4c43f42` | Apple M1 Max | 2408.201 ms | 791.917 ms | 80.1 MiB |
| 2027-01-01T09:09:53+00:00 | `17abf4c43f42` | Apple M1 Max | 2068.996 ms | 392.78 ms | 90.7 MiB |

