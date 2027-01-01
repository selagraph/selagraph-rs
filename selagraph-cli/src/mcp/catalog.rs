//! The static surface of the Selagraph MCP server: the protocol versions,
//! the server instructions, the tool definitions, the resources and the
//! prompts.
//!
//! Everything here is derived from the engine's built-in data — the built-in
//! model modules (`selagraph::modules::ModuleLibrary`), the model description
//! and JSON Schema projection (`selagraph::schema`) and the shipped diagnostic
//! catalogues (`selagraph::locales`) — so the resources the server serves and
//! the schemas of its tools agree with the engine by construction.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value as Json};

use selagraph::lml::Vocabulary;
use selagraph::modules::ModuleLibrary;

/// The MCP protocol versions the server speaks, newest first.
///
/// The server negotiates the version in `initialize`: a requested version in
/// this list is answered as requested, and any other version is answered with
/// the latest version this list names instead of being echoed back.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// The latest MCP protocol version the server speaks.
pub const LATEST_PROTOCOL_VERSION: &str = PROTOCOL_VERSIONS[0];

/// The instructions the server returns from `initialize`.
pub const INSTRUCTIONS: &str = "\
Selagraph is a model graph authoring language: a document is a programmable \
model graph whose types come from imported LutaML models. The tools expose the \
engine's verbs over a document given as `text` or as a `file` path (with an \
optional `base` directory for model imports): parse, check, fmt, diff, merge, \
review, evaluate, materialize, project, render, convert, matrix, round-trip, \
lock, test, protect, verify-chain, describe, types, import_lml, export_lml, \
profile_info, profile_validate and evaluator_check. Every tool result is a \
structured JSON object in `structuredContent` and the same JSON as a text \
content block; diagnostics carry the `{file, code, path, slot, value, \
constraint, message, suggestion, span}` shape of `selagraph check --format \
json`. Resources serve the specification index, the built-in models and types, \
the diagnostic catalogue and the canonical LML profiles (selm, primmel); \
prompts give the common validate, fix, project, convert, protect and review \
workflows. The LML/profile and evaluator tools import/export canonical LML 1.0, \
validate profile manifests and delegate Primmel executable semantics to an \
external evaluator (never reimplementing them; unavailable is degraded with \
SG-Evaluator-001). The server is stateless: requests need \
no session. Start a document with `selagraph_check` and read its diagnostics \
before projecting or converting it; use `selagraph_describe` or \
`selagraph_types` to discover the type values a model provides. When the \
server was started with `--root`, file and import paths are confined to those \
directories.";

/// The document tools: their name, title, description and annotations.
#[cfg(test)]
pub const TOOL_NAMES: &[&str] = &[
    "selagraph_parse",
    "selagraph_check",
    "selagraph_fmt",
    "selagraph_diff",
    "selagraph_merge",
    "selagraph_review",
    "selagraph_evaluate",
    "selagraph_materialize",
    "selagraph_project",
    "selagraph_render",
    "selagraph_convert",
    "selagraph_matrix",
    "selagraph_round_trip",
    "selagraph_lock",
    "selagraph_registry",
    "selagraph_test",
    "selagraph_protect",
    "selagraph_verify_chain",
    "selagraph_describe",
    "selagraph_types",
    "selagraph_import_lml",
    "selagraph_export_lml",
    "selagraph_profile_info",
    "selagraph_profile_validate",
    "selagraph_evaluator_check",
];

// --- JSON Schema helpers ------------------------------------------------------

fn source_properties() -> Json {
    json!({
        "file": {
            "type": "string",
            "description": "Path of the Selagraph document (confined to --root when configured)."
        },
        "text": {
            "type": "string",
            "description": "The Selagraph document text."
        },
        "base": {
            "type": "string",
            "description": "Directory model imports resolve relative to; the file's directory for a file source."
        }
    })
}

fn with_source_properties(extra: Json) -> Json {
    let mut properties = source_properties();
    let object = properties
        .as_object_mut()
        .expect("the source properties are an object");
    if let Some(extra) = extra.as_object() {
        for (key, value) in extra {
            object.insert(key.clone(), value.clone());
        }
    }
    properties
}

fn source_input_schema(extra: Json) -> Json {
    json!({
        "type": "object",
        "properties": with_source_properties(extra),
        "anyOf": [{"required": ["file"]}, {"required": ["text"]}],
        "not": {"required": ["file", "text"]},
        "additionalProperties": false
    })
}

fn optional_source_input_schema(extra: Json) -> Json {
    json!({
        "type": "object",
        "properties": with_source_properties(extra),
        "not": {"required": ["file", "text"]},
        "additionalProperties": false
    })
}

fn source_object_schema(description: &str) -> Json {
    json!({
        "type": "object",
        "description": description,
        "properties": source_properties(),
        "anyOf": [{"required": ["file"]}, {"required": ["text"]}],
        "not": {"required": ["file", "text"]},
        "additionalProperties": false
    })
}

fn diagnostic_schema() -> Json {
    json!({
        "type": "object",
        "properties": {
            "file": {"type": ["string", "null"]},
            "code": {"type": "string"},
            "path": {"type": "string"},
            "slot": {"type": ["string", "null"]},
            "value": {"type": ["string", "null"]},
            "constraint": {"type": ["string", "null"]},
            "message": {"type": "string"},
            "suggestion": {"type": ["string", "null"]},
            "span": {"type": ["object", "null"]}
        },
        "required": ["file", "code", "path", "message"]
    })
}

fn diagnostics_schema() -> Json {
    json!({
        "type": "array",
        "items": diagnostic_schema()
    })
}

fn loss_schema() -> Json {
    json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "reason": {"type": "string"}
        },
        "required": ["path", "reason"]
    })
}

fn output_schema(properties: Json, required: &[&str]) -> Json {
    let mut object = Map::new();
    object.insert("type".to_string(), json!("object"));
    let mut fields = Map::new();
    fields.insert("ok".to_string(), json!({"type": "boolean"}));
    fields.insert("diagnostics".to_string(), diagnostics_schema());
    if let Some(extra) = properties.as_object() {
        for (key, value) in extra {
            fields.insert(key.clone(), value.clone());
        }
    }
    object.insert("properties".to_string(), Json::Object(fields));
    let mut required_fields = vec![json!("ok"), json!("diagnostics")];
    for name in required {
        required_fields.push(json!(name));
    }
    object.insert("required".to_string(), Json::Array(required_fields));
    Json::Object(object)
}

fn tool_annotations(title: &str) -> Json {
    json!({
        "title": title,
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    input_schema: Json,
    output_schema: Json,
) -> Json {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": input_schema,
        "outputSchema": output_schema,
        "annotations": tool_annotations(title)
    })
}

fn target_property(description: &str) -> Json {
    json!({
        "type": "string",
        "description": description
    })
}

fn security_properties() -> Json {
    json!({
        "holder": {
            "type": "string",
            "description": "The active holder whose capabilities are checked."
        },
        "capabilities": {
            "description": "Capabilities by role to a holder or holders, or an array of `role=holder` strings.",
            "oneOf": [
                {
                    "type": "object",
                    "additionalProperties": {
                        "oneOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}}
                        ]
                    }
                },
                {
                    "type": "array",
                    "items": {"type": "string"}
                }
            ]
        },
        "keys": {
            "type": "object",
            "description": "Key material by key name: a passphrase for protected content or a PEM key for signing and verification.",
            "additionalProperties": {"type": "string"}
        },
        "now": {
            "type": "string",
            "description": "The evaluation instant, an ISO date or RFC 3339 timestamp."
        }
    })
}

// --- tools --------------------------------------------------------------------

/// The tool definitions of `tools/list`.
pub fn tool_definitions() -> Vec<Json> {
    let security = security_properties();
    vec![
        tool(
            "selagraph_parse",
            "Parse a Selagraph document",
            "Parse a Selagraph document and return its model graph as JSON with the parse diagnostics.",
            source_input_schema(json!({})),
            output_schema(
                json!({"graph": {"type": ["object", "null"]}}),
                &[],
            ),
        ),
        tool(
            "selagraph_check",
            "Check a Selagraph document",
            "Parse, statically check and evaluate a Selagraph document and return every diagnostic (parse, static check and evaluation).",
            source_input_schema(json!({})),
            output_schema(json!({}), &[]),
        ),
        tool(
            "selagraph_fmt",
            "Format a Selagraph document",
            "Return the canonical form of a Selagraph document, whether it changed, and optionally the unified diff. With `check: true`, `ok` is false when the document is not formatted.",
            source_input_schema(json!({
                "check": {
                    "type": "boolean",
                    "description": "Report `ok: false` when the document is not in canonical form."
                },
                "diff": {
                    "type": "boolean",
                    "description": "Include the unified diff between the source and the canonical form."
                }
            })),
            output_schema(
                json!({
                    "changed": {"type": "boolean"},
                    "formatted": {"type": "string"},
                    "diff": {"type": ["string", "null"]}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_diff",
            "Semantic diff of two documents",
            "Compute the semantic diff of two Selagraph documents by node identity and slot name, in the canonical diff order of Extension 10.",
            json!({
                "type": "object",
                "properties": {
                    "left": source_object_schema("The left document."),
                    "right": source_object_schema("The right document.")
                },
                "required": ["left", "right"],
                "additionalProperties": false
            }),
            output_schema(
                json!({
                    "equal": {"type": "boolean"},
                    "diff": {"type": "array", "items": {"type": "object"}}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_merge",
            "Three-way merge of documents",
            "Three-way merge of two Selagraph documents against a common base. A clean merge returns the merged text and graph; an unresolved conflict returns the conflicts and SG-Diff-002 diagnostics.",
            json!({
                "type": "object",
                "properties": {
                    "base": source_object_schema("The common base document."),
                    "ours": source_object_schema("Our side of the merge."),
                    "theirs": source_object_schema("Their side of the merge."),
                    "policy": {
                        "type": "string",
                        "enum": ["ours", "theirs", "both"],
                        "description": "Resolve conflicts with our side, their side or both values."
                    }
                },
                "required": ["base", "ours", "theirs"],
                "additionalProperties": false
            }),
            output_schema(
                json!({
                    "conflicts": {"type": "array", "items": {"type": "object"}},
                    "text": {"type": "string"},
                    "document": {"type": ["object", "null"]}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_review",
            "Review annotations of a document",
            "List the review annotations of a Selagraph document and validate their resolution states (SG-Diff-003); an optional baseline adds the semantic diff.",
            source_input_schema(json!({
                "baseline": source_object_schema("An optional baseline document whose diff against the document is returned.")
            })),
            output_schema(
                json!({
                    "reviews": {"type": "array", "items": {"type": "object"}},
                    "equal": {"type": "boolean"},
                    "diff": {"type": "array", "items": {"type": "object"}}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_evaluate",
            "Evaluate a Selagraph document",
            "Evaluate a Selagraph document over its own graph and return the evaluated model graph as JSON.",
            source_input_schema(json!({})),
            output_schema(
                json!({"graph": {"type": ["object", "null"]}}),
                &[],
            ),
        ),
        tool(
            "selagraph_materialize",
            "Materialize a model instance",
            "Materialize the typed nodes of a Selagraph document into the classes of its imported models and write each through the model's own wire mapping (json, yaml, xml, toml or key_value).",
            source_input_schema(json!({
                "format": {
                    "type": "string",
                    "enum": ["json", "yaml", "xml", "toml", "key_value"],
                    "description": "The model wire format; `json` by default."
                }
            })),
            output_schema(
                json!({
                    "format": {"type": "string"},
                    "instances": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": {"type": "string"},
                                "type": {"type": "string"},
                                "text": {"type": "string"}
                            },
                            "required": ["path", "type", "text"]
                        }
                    }
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_project",
            "Project a Selagraph document",
            "Evaluate a Selagraph document and project it to a target (json, yaml, xml, csv, text, jsonld, html, pdf, svg, epub, toml, lml, urn, rdf, mathml, latex, omml, openmath, cml, skos, rxl, niso-sts, jats, dita, s1000d, iirds, aas-json, linkml, shacl, owl, xliff, mermaid, plantuml, gml). The R4 targets cgm, emf, wmf, ps, png, apng, mng and jng are recognised and diagnosed as unsupported.",
            source_input_schema(json!({
                "target": target_property("The projection target; `json` by default.")
            })),
            output_schema(
                json!({
                    "target": {"type": "string"},
                    "encoding": {"type": "string"},
                    "output": {"type": "string"},
                    "output_hex": {"type": "string"},
                    "bytes": {"type": "integer"}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_render",
            "Render a Selagraph document",
            "Evaluate a Selagraph document and render it to a projection target with the CLI render options: HTML theme and highlighting, source map, streaming chunks and a security materialization view.",
            source_input_schema(json!({
                "target": target_property("The projection target; `json` by default."),
                "theme": {
                    "type": "string",
                    "enum": ["default", "light", "dark", "print"],
                    "description": "The stylesheet the html target embeds."
                },
                "highlight": {
                    "type": "boolean",
                    "description": "Syntax-highlight code blocks in the html target."
                },
                "source_map": {
                    "type": "boolean",
                    "description": "Include the projection's source map (cannot be combined with `stream`)."
                },
                "stream": {
                    "type": "boolean",
                    "description": "Return the projected nodes as ordered chunks (cannot be combined with `source_map`)."
                },
                "locale": {
                    "type": "string",
                    "description": "Localize diagnostic messages in this locale tag (en, ja, fr)."
                },
                "view": {
                    "type": "string",
                    "enum": ["full", "protected", "sanitized"],
                    "description": "The security materialization view."
                },
                "holder": security["holder"],
                "capabilities": security["capabilities"],
                "keys": security["keys"],
                "now": security["now"]
            })),
            output_schema(
                json!({
                    "target": {"type": "string"},
                    "encoding": {"type": "string"},
                    "output": {"type": "string"},
                    "output_hex": {"type": "string"},
                    "bytes": {"type": "integer"},
                    "losses": {"type": "array", "items": loss_schema()},
                    "source_map": {"type": ["object", "null"]},
                    "chunks": {"type": "array", "items": {"type": "object"}}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_convert",
            "Convert between document surfaces",
            "Convert a document between Selagraph and AsciiDoc, Markdown, reStructuredText, CHAM, Pandoc JSON, NISO STS, JATS 1.4, DITA, S1000D, iiRDS, AAS JSON, LinkML, SHACL, OWL/Turtle or XLIFF 2.2, with the loss report; `round_trip: true` projects and reads back one surface and reports the graph differences.",
            source_input_schema(json!({
                "from": {
                    "type": "string",
                    "description": "The source surface: sel, asciidoc (adoc), markdown (md), rst, cham, pandoc-json, niso-sts, jats, dita, s1000d, iirds, aas-json, linkml, shacl, owl or xliff; the file extension's or content's surface when omitted."
                },
                "to": {
                    "type": "string",
                    "description": "The target surface; `sel` by default."
                },
                "round_trip": {
                    "type": "boolean",
                    "description": "With `from: sel`: project, read back and report the differences."
                }
            })),
            output_schema(
                json!({
                    "text": {"type": "string"},
                    "losses": {"type": "array", "items": loss_schema()},
                    "differences": {"type": "array", "items": {"type": "string"}},
                    "class": {"type": "string"},
                    "surface": {"type": "string"}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_matrix",
            "Projection matrix of the loaded models",
            "Return the projection matrix rows declared by the models a document loads (R4).",
            source_input_schema(json!({})),
            output_schema(
                json!({
                    "matrix": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "type": {"type": "string"},
                                "model": {"type": "string"},
                                "projection": {"type": "string"},
                                "target": {"type": "string"},
                                "description": {"type": "string"}
                            },
                            "required": ["type", "model", "projection", "target"]
                        }
                    }
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_round_trip",
            "Canonical round trip of a document",
            "Format a Selagraph document, parse its canonical form and report the differences of the two graphs.",
            source_input_schema(json!({})),
            output_schema(
                json!({
                    "lossless": {"type": "boolean"},
                    "differences": {"type": "array", "items": {"type": "string"}}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_lock",
            "Resolve model imports into a lockfile",
            "Resolve the model imports of a document, verify them against an existing selagraph.lock and return the deterministic lockfile text and entries without writing a file. The optional `registry`, `registry_url`, `cache_dir` and `offline` options configure the registry lookup for the call.",
            source_input_schema(json!({
                "registry": {
                    "type": "string",
                    "description": "Local model registry directory (confined to --root when configured)."
                },
                "registry_url": {
                    "type": "string",
                    "description": "Remote model registry base URL."
                },
                "cache_dir": {
                    "type": "string",
                    "description": "Content-addressed registry cache directory (confined to --root when configured)."
                },
                "offline": {
                    "type": "boolean",
                    "description": "Disable network access for the lookup."
                }
            })),
            output_schema(
                json!({
                    "lock": {"type": "string"},
                    "lockfile": {"type": "string"},
                    "entries": {"type": "object"}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_registry",
            "Model registry lookup, cache and verification",
            "Resolve a model through the lockfile pin, the local registry, the project-local registry/ directory and the remote/default registry (SELAGRAPH_REGISTRY_URL); verify the registry index, transparency record and model checksum; inspect the content-addressed cache.",
            json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["resolve", "verify", "cache", "info"],
                        "description": "The registry operation."
                    },
                    "module": {
                        "type": "string",
                        "description": "The model module name (required for resolve, optional for verify)."
                    },
                    "constraint": {
                        "type": "string",
                        "description": "The version constraint (e.g. 1, 1.0, 1.0.0); the latest admitted version when omitted."
                    },
                    "base": {
                        "type": "string",
                        "description": "Base directory for the lockfile and project-local registry/ (confined to --root when configured)."
                    },
                    "registry": {
                        "type": "string",
                        "description": "Local model registry directory (confined to --root when configured)."
                    },
                    "registry_url": {
                        "type": "string",
                        "description": "Remote model registry base URL."
                    },
                    "cache_dir": {
                        "type": "string",
                        "description": "Content-addressed registry cache directory (confined to --root when configured)."
                    },
                    "offline": {
                        "type": "boolean",
                        "description": "Disable network access for the lookup."
                    }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
            output_schema(
                json!({
                    "module": {"type": "string"},
                    "version": {"type": "string"},
                    "location": {"type": "string"},
                    "checksum": {"type": "string"},
                    "path": {"type": "string"},
                    "source": {"type": "string"},
                    "transparency": {"type": "string"},
                    "cached": {"type": "boolean"},
                    "verification": {"type": "object"},
                    "cache": {"type": "object"},
                    "config": {"type": "object"}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_test",
            "Run the conformance suite",
            "Run the Selagraph conformance suite from a directory (`dir`) or from an in-memory map of path to file text (`files`), optionally restricted to one conformance class.",
            json!({
                "type": "object",
                "properties": {
                    "dir": {
                        "type": "string",
                        "description": "Directory of the conformance suite (confined to --root when configured)."
                    },
                    "files": {
                        "type": "object",
                        "description": "Suite files by suite-relative path.",
                        "additionalProperties": {"type": "string"}
                    },
                    "class": {
                        "type": "string",
                        "enum": ["reader", "evaluator", "validator", "projector", "engine"],
                        "description": "The conformance class; `engine` (every case) by default."
                    }
                },
                "not": {"required": ["dir", "files"]},
                "additionalProperties": false
            }),
            output_schema(
                json!({
                    "passed": {"type": "integer"},
                    "failed": {"type": "integer"},
                    "failures": {"type": "array", "items": {"type": "object"}},
                    "error": {"type": "string"}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_protect",
            "Protect a document",
            "Run the Extension 7 protection pipeline on a document: classify nodes, encrypt protected content, mute muted content and sign chain anchors; return the protected document projected to `target`.",
            source_input_schema({
                let mut extra = Map::new();
                extra.insert("target".to_string(), target_property("The projection target of the protected document; `json` by default."));
                for (key, value) in security.as_object().expect("security properties are an object") {
                    extra.insert(key.clone(), value.clone());
                }
                Json::Object(extra)
            }),
            output_schema(
                json!({
                    "target": {"type": "string"},
                    "encoding": {"type": "string"},
                    "output": {"type": "string"},
                    "output_hex": {"type": "string"},
                    "bytes": {"type": "integer"},
                    "classifications": {"type": "object"},
                    "anchors": {"type": "array", "items": {"type": "object"}},
                    "muted": {"type": "object"},
                    "protected": {"type": "array", "items": {"type": "string"}}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_verify_chain",
            "Verify chain anchors",
            "Verify the chain anchors of a document (Extension 7): parents, signer, payload hash, signature and monotonic timestamps.",
            source_input_schema(security.clone()),
            output_schema(
                json!({
                    "anchors": {"type": "array", "items": {"type": "object"}},
                    "verified": {"type": "boolean"}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_describe",
            "Describe a type value",
            "Describe a type value: the `model.describe(<type>)` value and the JSON Schema of its class. Without a document the built-in modules are loaded.",
            {
                let extra = json!({
                    "type": {
                        "type": "string",
                        "description": "The type value to describe, such as rice.sample."
                    }
                });
                let mut schema = optional_source_input_schema(extra);
                schema["required"] = json!(["type"]);
                schema
            },
            output_schema(
                json!({
                    "type": {"type": "string"},
                    "describe": {"type": ["object", "null"]},
                    "schema": {"type": ["object", "null"]}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_types",
            "List available type values",
            "List the type values a document has available (its nodes' types then its resolved vocabulary), or the type values of the built-in modules when no document is given.",
            optional_source_input_schema(json!({})),
            output_schema(
                json!({
                    "types": {"type": "array", "items": {"type": "string"}},
                    "modules": {"type": "array", "items": {"type": "string"}}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_import_lml",
            "Import canonical LML",
            "Parse canonical LML 1.0 text through lutaml-rs and return the deterministic canonical form, its construct coverage, profile requirements and diagnostics with source spans.",
            json!({
                "type": "object",
                "properties": {
                    "text": {"type": "string", "description": "The canonical LML text to import."},
                    "base": {"type": "string", "description": "Optional base directory for relative includes."}
                },
                "required": ["text"],
                "additionalProperties": false
            }),
            output_schema(
                json!({
                    "lml_version": {"type": ["string", "null"]},
                    "canonical": {"type": "string"},
                    "is_canonical": {"type": "boolean"},
                    "fixed_point": {"type": "boolean"},
                    "coverage": {"type": "object"},
                    "requires": {"type": "array", "items": {"type": "string"}},
                    "namespaces": {"type": "array", "items": {"type": "object"}}
                }),
                &["canonical", "fixed_point"]
            ),
        ),
        tool(
            "selagraph_export_lml",
            "Export canonical LML",
            "Export a Selagraph document to canonical LML text (load → dump fixed point).",
            source_input_schema(json!({})),
            output_schema(
                json!({
                    "output": {"type": "string"},
                    "fixed_point": {"type": "boolean"}
                }),
                &["output", "fixed_point"]
            ),
        ),
        tool(
            "selagraph_profile_info",
            "Inspect a canonical LML profile",
            "Return the manifest, manifest LML, published model LML and capability declaration of a built-in profile (`selm` or `primmel`).",
            json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "The profile name or prefix: selm, selagraph, primmel."}
                },
                "required": ["name"],
                "additionalProperties": false
            }),
            output_schema(
                json!({
                    "profile": {"type": "object"},
                    "manifest_lml": {"type": "string"},
                    "model_lml": {"type": "string"},
                    "capabilities": {"type": "object"}
                }),
                &["profile", "manifest_lml", "model_lml", "capabilities"]
            ),
        ),
        tool(
            "selagraph_profile_validate",
            "Validate a canonical LML profile document",
            "Validate a canonical LML profile manifest, a profile-aware canonical LML document or a `.selm` model: requirements, manifest fields, namespace declarations and foreign-profile delegation.",
            source_input_schema(json!({})),
            output_schema(
                json!({
                    "manifest": {"type": ["object", "null"]},
                    "requirements": {"type": "array", "items": {"type": "object"}},
                    "foreign": {"type": "array", "items": {"type": "object"}}
                }),
                &[]
            ),
        ),
        tool(
            "selagraph_evaluator_check",
            "Delegate to the external evaluator",
            "Delegate check, coverage, verdict or evaluation of canonical LML text to the external Primmel evaluator; returns structured results with provenance, or the explicit degraded diagnostic SG-Evaluator-001 when the evaluator is unavailable. No verdict is fabricated.",
            source_input_schema(json!({
                "query": {
                    "type": "string",
                    "description": "The evaluator query: check (default), coverage, verdict or evaluate."
                },
                "provider": {
                    "type": "string",
                    "description": "The semantics provider (primmel by default)."
                },
                "subject": {
                    "type": "string",
                    "description": "Optional subject or instance id the query names."
                },
                "roots": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Root directories for path confinement."
                }
            })),
            output_schema(
                json!({
                    "status": {"type": "string"},
                    "provider": {"type": "string"},
                    "query": {"type": "string"},
                    "results": {"type": ["object", "array", "string", "number", "boolean", "null"]},
                    "provenance": {"type": "object"}
                }),
                &["status", "provider", "query"]
            ),
        ),
    ]
}

// --- resources ----------------------------------------------------------------

/// The specification series: identifier, title and summary.
const SPEC_DOCS: &[(&str, &str, &str)] = &[
    (
        "core-0",
        "Core 0 — The model graph",
        "Selagraph as a model graph authoring language: the text model, LML models and imported models as nodes of one programmable graph; projection and flattening into configurable formats.",
    ),
    (
        "core-1",
        "Core I — The language",
        "Every construct of syntax v2: the preamble, headings and title delegation, nesting styles, blocks, declarations and value forms, typed constructs and slot-first components, inline constructs, references, include and the expression language.",
    ),
    (
        "core-2",
        "Core II — Models and evaluation",
        "The model layer, the document profile, evaluation, static checking, incremental and streaming evaluation, templates and views, validation, canonical serialization and machine-readable model descriptions.",
    ),
    (
        "ext-model",
        "Extension 1 — Models and vocabulary",
        "The model vocabulary: namespaces, classes, slots, instances, mappings, transforms, profiles, regions, documentation and deprecation.",
    ),
    (
        "ext-surfaces",
        "Extension 2 — Document surfaces",
        "Import and project AsciiDoc, Markdown, reStructuredText, CHAM, Pandoc JSON, NISO STS, JATS 1.4, DITA, S1000D, iiRDS, AAS JSON, LinkML, SHACL, OWL/Turtle and XLIFF 2.2, with loss reports and round-trip classes.",
    ),
    (
        "ext-projections",
        "Extension 3 — Projections",
        "Projection targets and flattening, declared projections, the projection matrix, determinism, escaping, lossiness, localization and accessibility.",
    ),
    (
        "ext-templates",
        "Extension 4 — Templates and views",
        "Typed model constructors, templates, views as default projection, template calls and parameters.",
    ),
    (
        "ext-rules",
        "Extension 5 — Rules and validation",
        "Rules, assertions and validation diagnostics.",
    ),
    (
        "ext-types",
        "Extension 6 — Types and values",
        "Types and value forms: quantities, temporal values, versions, formulas, intervals and localization.",
    ),
    (
        "ext-security",
        "Extension 7 — Security",
        "Classification, protection, muting, content-addressed stores, chain anchors, capabilities and keys (Engyon/enprot).",
    ),
    (
        "ext-annotation",
        "Extension 8 — Annotation profiles",
        "Annotation profiles, markers, registries, references and the CHAM profile for classical Han texts.",
    ),
    (
        "ext-domains",
        "Extension 9 — Domain models",
        "Domain models and their vocabularies, including glossarist, relaton, pubid and edoxen models.",
    ),
    (
        "ext-change",
        "Extension 10 — Change, diff and review",
        "Semantic diff, canonical diff, three-way merge, change sets and review annotations.",
    ),
    (
        "ext-collection",
        "Extension 11 — Collections",
        "Collection documents, their members and their resolution.",
    ),
    ("r1", "R1 — Syntax card", "A quick reference card of the syntax."),
    (
        "r2",
        "R2 — Rosetta",
        "Side-by-side syntax and output examples across surfaces.",
    ),
    (
        "r3",
        "R3 — Diagnostics catalogue",
        "The diagnostic codes, their fields and their messages.",
    ),
    (
        "r4",
        "R4 — Projection matrix",
        "The projection matrix generated from the loaded models.",
    ),
    (
        "r5",
        "R5 — Model library catalogue",
        "The catalogue of model library namespaces and classes.",
    ),
    ("r6", "R6 — Glossary", "Terms used by the specification."),
    (
        "r7",
        "R7 — Grammar reference",
        "The EBNF grammar of the native syntax and error recovery.",
    ),
    (
        "r8",
        "R8 — Conformance suite",
        "The conformance suite layout, cases and conformance classes.",
    ),
    (
        "g1",
        "G1 — Migration",
        "Migrating edition-4 documents and Ceradoc content to Selagraph.",
    ),
    (
        "g2",
        "G2 — Ten minutes",
        "A ten-minute introduction to Selagraph.",
    ),
    (
        "g3",
        "G3 — Authoring a model",
        "How to author a model in LML and the Selagraph model extension.",
    ),
    (
        "g4",
        "G4 — Sample corpus",
        "The sample corpus of syntax-v2 documents.",
    ),
    (
        "g5",
        "G5 — The toolchain",
        "The command line, engine verbs, language server and MCP server.",
    ),
];

fn doc_url(id: &str) -> String {
    format!("https://www.selagraph.org/docs/{id}/")
}

fn doc_source_url(id: &str) -> String {
    format!("https://github.com/selagraph/docs/blob/main/sources/{id}/document.adoc")
}

fn docs_index_markdown() -> String {
    let mut text = String::from(
        "# Selagraph specifications\n\nThe Core, Extension, Reference and Guide series of the Selagraph specification. Each entry is a resource `selagraph://docs/<id>`; the normative specification is published at https://www.selagraph.org/docs/.\n\n| Resource | Title | Summary |\n|---|---|---|\n",
    );
    for (id, title, summary) in SPEC_DOCS {
        text.push_str(&format!(
            "| `selagraph://docs/{id}` | {title} | {summary} |\n"
        ));
    }
    text
}

fn doc_markdown(id: &str, title: &str, summary: &str) -> String {
    format!(
        "# {title}\n\n{summary}\n\n- Specification: {}\n- Source: {}\n",
        doc_url(id),
        doc_source_url(id)
    )
}

fn resource(uri: String, name: &str, title: &str, description: &str, mime_type: &str) -> Json {
    json!({
        "uri": uri,
        "name": name,
        "title": title,
        "description": description,
        "mimeType": mime_type
    })
}

/// The resource definitions of `resources/list`.
pub fn resource_definitions() -> Vec<Json> {
    let mut resources = vec![resource(
        "selagraph://docs/index".to_string(),
        "docs/index",
        "Specification index",
        "The index of the Selagraph specification series (Core, Extensions, References, Guides).",
        "text/markdown",
    )];
    for (id, title, summary) in SPEC_DOCS {
        resources.push(resource(
            format!("selagraph://docs/{id}"),
            &format!("docs/{id}"),
            title,
            summary,
            "text/markdown",
        ));
    }
    resources.push(resource(
        "selagraph://models".to_string(),
        "models",
        "Built-in models",
        "The built-in model modules, their classes, enums and title regions.",
        "application/json",
    ));
    let library = ModuleLibrary::builtin();
    for module in library.modules() {
        resources.push(resource(
            format!("selagraph://models/{}", module.name),
            &format!("models/{}", module.name),
            &format!("Built-in model `{}`", module.name),
            "The classes, enums and regions of one built-in model module.",
            "application/json",
        ));
    }
    resources.push(resource(
        "selagraph://profiles".to_string(),
        "profiles",
        "Canonical LML profiles",
        "The built-in canonical LML profiles (selm, primmel), their manifests and capability declarations.",
        "application/json",
    ));
    for manifest in selagraph::profile::registry().manifests() {
        resources.push(resource(
            format!("selagraph://profiles/{}", manifest.namespace),
            &format!("profiles/{}", manifest.namespace),
            &format!("Canonical LML profile `{}`", manifest.namespace),
            "The manifest, manifest LML, published model LML and capability declaration of one profile.",
            "application/json",
        ));
        resources.push(resource(
            format!("selagraph://profiles/{}/model", manifest.namespace),
            &format!("profiles/{}/model", manifest.namespace),
            &format!("Model of canonical LML profile `{}`", manifest.namespace),
            "The published canonical LML model file of one profile.",
            "text/plain",
        ));
    }
    resources.push(resource(
        "selagraph://types".to_string(),
        "types",
        "Built-in type values",
        "Every type value the built-in model modules declare, with its class, model and description.",
        "application/json",
    ));
    resources.push(resource(
        "selagraph://diagnostics".to_string(),
        "diagnostics",
        "Diagnostic catalogue",
        "Every diagnostic code of the shipped message catalogues (en, ja, fr) and its templates.",
        "application/json",
    ));
    resources
}

/// The resource templates of `resources/templates/list`.
pub fn resource_templates() -> Vec<Json> {
    vec![
        json!({
            "uriTemplate": "selagraph://types/{type}",
            "name": "type-description",
            "title": "Type description",
            "description": "The `model.describe` value and JSON Schema of a built-in type value, such as rice.sample.",
            "mimeType": "application/json"
        }),
        json!({
            "uriTemplate": "selagraph://profiles/{profile}",
            "name": "profile-info",
            "title": "Canonical LML profile",
            "description": "The manifest, published model and capabilities of a built-in canonical LML profile, such as selm or primmel.",
            "mimeType": "application/json"
        }),
        json!({
            "uriTemplate": "selagraph://profiles/{profile}/model",
            "name": "profile-model",
            "title": "Canonical LML profile model",
            "description": "The published canonical LML model file of a profile, such as selm or primmel.",
            "mimeType": "text/plain"
        }),
        json!({
            "uriTemplate": "selagraph://diagnostics/{code}",
            "name": "diagnostic-code",
            "title": "Diagnostic code",
            "description": "The templates of one diagnostic code across the shipped locales, such as SG-Lex-001.",
            "mimeType": "application/json"
        }),
    ]
}

fn builtin_vocabulary() -> Vocabulary {
    ModuleLibrary::builtin().vocabulary()
}

fn class_entry(class: &selagraph::lml::ClassSchema, model: &str) -> Json {
    json!({
        "type": class.type_value,
        "model": model,
        "class": class.name,
        "abstract": class.is_abstract,
        "description": class.description,
        "slots": class.slot_order
    })
}

fn enum_entry(enumeration: &selagraph::lml::EnumSchema, model: &str) -> Json {
    json!({
        "type": enumeration.type_value,
        "model": model,
        "enum": true,
        "description": enumeration.description,
        "values": enumeration
            .values
            .iter()
            .map(|value| value.name.clone())
            .collect::<Vec<_>>()
    })
}

fn model_json(name: &str) -> Json {
    let library = ModuleLibrary::builtin();
    let vocabulary = library.vocabulary();
    let Some(module) = library.module(name) else {
        return Json::Null;
    };
    let schema = vocabulary.module(name);
    let classes: Vec<Json> = schema
        .map(|schema| {
            schema
                .classes
                .values()
                .map(|class| class_entry(class, name))
                .collect()
        })
        .unwrap_or_default();
    let enums: Vec<Json> = schema
        .map(|schema| {
            schema
                .enums
                .values()
                .map(|enumeration| enum_entry(enumeration, name))
                .collect()
        })
        .unwrap_or_default();
    let regions: Vec<Json> = module
        .regions
        .iter()
        .map(|(path, region)| {
            json!({
                "path": path,
                "titles": region.titles
            })
        })
        .collect();
    json!({
        "name": module.name,
        "version": schema.and_then(|schema| schema.version.clone()),
        "classes": classes,
        "enums": enums,
        "regions": regions
    })
}

fn models_json() -> Json {
    let library = ModuleLibrary::builtin();
    let modules: Vec<Json> = library
        .modules()
        .map(|module| model_json(&module.name))
        .collect();
    let count = modules.len();
    json!({"modules": modules, "count": count})
}

fn types_json() -> Json {
    let vocabulary = builtin_vocabulary();
    let mut entries = Vec::new();
    for (name, module) in &vocabulary.modules {
        for class in module.classes.values() {
            entries.push(class_entry(class, name));
        }
        for enumeration in module.enums.values() {
            entries.push(enum_entry(enumeration, name));
        }
    }
    let count = entries.len();
    json!({"types": entries, "count": count})
}

fn type_resource(type_value: &str) -> Option<Json> {
    let vocabulary = builtin_vocabulary();
    if vocabulary.class(type_value).is_none() && vocabulary.enumeration(type_value).is_none() {
        return None;
    }
    Some(json!({
        "type": type_value,
        "describe": selagraph::schema::describe(&vocabulary, type_value),
        "schema": selagraph::schema::json_schema(&vocabulary, type_value)
    }))
}

fn diagnostics_json() -> Json {
    let locales = selagraph::locales::supported_locales();
    let codes = selagraph::locales::codes();
    let entries: Vec<Json> = codes
        .iter()
        .map(|code| {
            let mut messages = Map::new();
            for locale in &locales {
                if let Some(template) = selagraph::locales::template(locale, code) {
                    messages.insert(locale.to_string(), json!(template));
                }
            }
            json!({"code": code, "messages": messages})
        })
        .collect();
    let count = entries.len();
    json!({
        "locales": locales,
        "codes": entries,
        "count": count,
        "fields": {
            "diagnostic": ["file", "code", "path", "slot", "value", "constraint", "message", "suggestion", "span"],
            "placeholders": ["{code}", "{path}", "{slot}", "{value}", "{detail}"]
        }
    })
}

fn diagnostic_code_resource(code: &str) -> Option<Json> {
    if !selagraph::locales::codes().contains(&code) {
        return None;
    }
    let mut messages = Map::new();
    for locale in selagraph::locales::supported_locales() {
        if let Some(template) = selagraph::locales::template(locale, code) {
            messages.insert(locale.to_string(), json!(template));
        }
    }
    Some(json!({"code": code, "messages": messages}))
}

/// Read a resource: `Ok` is the MCP `resources/read` result, `Err` the
/// message of a resource that does not exist.
pub fn read_resource(uri: &str) -> Result<Json, String> {
    let (mime_type, text) = if uri == "selagraph://docs/index" {
        ("text/markdown", docs_index_markdown())
    } else if let Some(doc_id) = uri.strip_prefix("selagraph://docs/") {
        let Some((id, title, summary)) = SPEC_DOCS
            .iter()
            .find(|(candidate, _, _)| *candidate == doc_id)
        else {
            return Err(format!("resource not found: {uri}"));
        };
        ("text/markdown", doc_markdown(id, title, summary))
    } else if uri == "selagraph://models" {
        ("application/json", models_json().to_string())
    } else if let Some(name) = uri.strip_prefix("selagraph://models/") {
        let model = model_json(name);
        if model.is_null() {
            return Err(format!("resource not found: {uri}"));
        }
        ("application/json", model.to_string())
    } else if uri == "selagraph://profiles" {
        (
            "application/json",
            selagraph::profile::list_json().to_string(),
        )
    } else if let Some(rest) = uri.strip_prefix("selagraph://profiles/") {
        if let Some(profile) = rest.strip_suffix("/model") {
            let Some(model) = selagraph::profile::model_for(profile) else {
                return Err(format!("resource not found: {uri}"));
            };
            ("text/plain", model)
        } else {
            let Some(info) = selagraph::profile::profile_info(rest) else {
                return Err(format!("resource not found: {uri}"));
            };
            ("application/json", info.to_string())
        }
    } else if uri == "selagraph://types" {
        ("application/json", types_json().to_string())
    } else if let Some(type_value) = uri.strip_prefix("selagraph://types/") {
        let Some(resource) = type_resource(type_value) else {
            return Err(format!("resource not found: {uri}"));
        };
        ("application/json", resource.to_string())
    } else if uri == "selagraph://diagnostics" {
        ("application/json", diagnostics_json().to_string())
    } else if let Some(code) = uri.strip_prefix("selagraph://diagnostics/") {
        let Some(resource) = diagnostic_code_resource(code) else {
            return Err(format!("resource not found: {uri}"));
        };
        ("application/json", resource.to_string())
    } else {
        return Err(format!("resource not found: {uri}"));
    };
    Ok(json!({
        "contents": [{
            "uri": uri,
            "mimeType": mime_type,
            "text": text
        }]
    }))
}

// --- prompts ------------------------------------------------------------------

struct PromptSpec {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    arguments: &'static [(&'static str, &'static str, bool)],
}

const PROMPTS: &[PromptSpec] = &[
    PromptSpec {
        name: "validate",
        title: "Validate a document",
        description: "Check a Selagraph document, explain every diagnostic and report its status.",
        arguments: &[
            ("file", "Path of the Selagraph document to validate.", true),
            (
                "locale",
                "Optional locale tag for the explanation (en, ja, fr).",
                false,
            ),
        ],
    },
    PromptSpec {
        name: "fix",
        title: "Fix a document",
        description:
            "Check, diagnose and fix a Selagraph document, then verify its canonical form.",
        arguments: &[("file", "Path of the Selagraph document to fix.", true)],
    },
    PromptSpec {
        name: "project",
        title: "Project a document",
        description:
            "Evaluate and project a Selagraph document to a target and report projection losses.",
        arguments: &[
            ("file", "Path of the Selagraph document to project.", true),
            ("target", "The projection target (json by default).", false),
        ],
    },
    PromptSpec {
        name: "convert",
        title: "Convert a document",
        description:
            "Convert a document between Selagraph and another surface, with the loss report.",
        arguments: &[
            ("file", "Path of the document to convert.", true),
            (
                "from",
                "The source surface (sel, asciidoc, markdown, rst, cham, pandoc-json, niso-sts, jats, dita, s1000d, iirds, aas-json, linkml, shacl, owl, xliff).",
                false,
            ),
            ("to", "The target surface (sel by default).", false),
        ],
    },
    PromptSpec {
        name: "protect",
        title: "Protect and verify a document",
        description: "Run the protection pipeline on a document and verify its chain anchors.",
        arguments: &[
            ("file", "Path of the Selagraph document to protect.", true),
            (
                "holder",
                "The active holder whose capabilities are checked.",
                false,
            ),
        ],
    },
    PromptSpec {
        name: "review",
        title: "Review a document",
        description: "Review a document's annotations and diff it against a baseline.",
        arguments: &[
            ("file", "Path of the Selagraph document to review.", true),
            (
                "baseline",
                "Optional path of the baseline document to diff against.",
                false,
            ),
        ],
    },
];

fn prompt_argument_value(args: &BTreeMap<String, String>, name: &str, default: &str) -> String {
    match args.get(name) {
        Some(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => default.to_string(),
    }
}

fn prompt_text(spec: &PromptSpec, args: &BTreeMap<String, String>) -> String {
    let file = prompt_argument_value(args, "file", "<file>");
    match spec.name {
        "validate" => {
            let locale = prompt_argument_value(args, "locale", "en");
            format!(
                "Validate the Selagraph document at `{file}`.\n\n1. Call `selagraph_check` with {{\"file\": \"{file}\"}}.\n2. If the result has diagnostics, explain each one in locale `{locale}`: its code, path, slot, message and suggested fix.\n3. If `ok` is true, say the document is valid and summarize the document's type and section count from the parsed graph.\n4. Do not modify the document unless asked; if it cannot be read, report the SG-IO-001 diagnostic."
            )
        }
        "fix" => format!(
            "Fix the Selagraph document at `{file}`.\n\n1. Call `selagraph_check` with {{\"file\": \"{file}\"}} and list the diagnostics.\n2. Fix the reported problems in the document (syntax, slot types, required slots, references), keeping the author's content and title delegation intact.\n3. Call `selagraph_fmt` with {{\"file\": \"{file}\", \"check\": true, \"diff\": true}}; apply the canonical form if it differs.\n4. Re-run `selagraph_check` and `selagraph_round_trip` to confirm the document is clean and lossless. Report what changed and the remaining diagnostics, if any."
        ),
        "project" => {
            let target = prompt_argument_value(args, "target", "json");
            format!(
                "Project the Selagraph document at `{file}` to `{target}`.\n\n1. Call `selagraph_check` with {{\"file\": \"{file}\"}} and stop if it reports diagnostics.\n2. Call `selagraph_render` with {{\"file\": \"{file}\", \"target\": \"{target}\"}} (add `\"highlight\": true` or a `\"theme\"` for html where useful).\n3. Report the projected output or a summary of it, and every entry of the `losses` array (path and reason) when the target is lossy. Mention `selagraph_materialize` for model wire mappings when the document imports a model."
            )
        }
        "convert" => {
            let from = prompt_argument_value(args, "from", "the file extension");
            let to = prompt_argument_value(args, "to", "sel");
            format!(
                "Convert the document at `{file}` from {from} to `{to}`.\n\n1. Call `selagraph_convert` with {{\"file\": \"{file}\", \"to\": \"{to}\"}} (pass `\"from\"` when the extension does not name the surface).\n2. Report the converted text and every entry of the `losses` array (path and reason).\n3. When the source is `sel`, call `selagraph_convert` again with `\"round_trip\": true` to report the round-trip class and differences."
            )
        }
        "protect" => {
            let holder = prompt_argument_value(args, "holder", "the default holder");
            format!(
                "Protect the Selagraph document at `{file}` as {holder}.\n\n1. Call `selagraph_protect` with {{\"file\": \"{file}\", \"holder\": \"{holder}\"}} and report the classifications, protected paths, muted addresses and chain anchors.\n2. Call `selagraph_verify_chain` with {{\"file\": \"{file}\", \"holder\": \"{holder}\"}} and report each anchor's status.\n3. Never print key material or passphrases; name the keys used instead."
            )
        }
        "review" => {
            let baseline = match args.get("baseline") {
                Some(value) if !value.trim().is_empty() => format!(
                    "3. Call `selagraph_diff` with {{\"left\": {{\"file\": \"{value}\"}}, \"right\": {{\"file\": \"{file}\"}}}} and summarize the semantic changes."
                ),
                _ => "3. No baseline was given; report the annotations alone.".to_string(),
            };
            let baseline_argument = match args.get("baseline") {
                Some(value) if !value.trim().is_empty() => {
                    format!(", \"baseline\": {{\"file\": \"{value}\"}}")
                }
                _ => String::new(),
            };
            format!(
                "Review the Selagraph document at `{file}`.\n\n1. Call `selagraph_review` with {{\"file\": \"{file}\"{baseline_argument}}} and list each annotation's path, reviewer, date, target, state and text.\n2. Report SG-Diff-003 diagnostics when an annotation's state is outside open, accepted, rejected and resolved.\n{baseline}"
            )
        }
        _ => String::new(),
    }
}

/// The prompt definitions of `prompts/list`.
pub fn prompt_definitions() -> Vec<Json> {
    PROMPTS
        .iter()
        .map(|spec| {
            let arguments: Vec<Json> = spec
                .arguments
                .iter()
                .map(|(name, description, required)| {
                    json!({
                        "name": name,
                        "description": description,
                        "required": required
                    })
                })
                .collect();
            json!({
                "name": spec.name,
                "title": spec.title,
                "description": spec.description,
                "arguments": arguments
            })
        })
        .collect()
}

/// Resolve a `prompts/get` request: `Ok` is the result, `Err` an invalid
/// params message (unknown prompt or missing required argument).
pub fn prompt_get(name: &str, arguments: &Map<String, Json>) -> Result<Json, String> {
    let Some(spec) = PROMPTS.iter().find(|spec| spec.name == name) else {
        return Err(format!("unknown prompt `{name}`"));
    };
    let mut values = BTreeMap::new();
    for (argument, _, required) in spec.arguments {
        match arguments.get(*argument) {
            Some(Json::String(value)) => {
                values.insert((*argument).to_string(), value.clone());
            }
            Some(Json::Null) | None => {
                if *required {
                    return Err(format!(
                        "the prompt `{name}` needs the argument `{argument}`"
                    ));
                }
            }
            Some(_) => {
                return Err(format!("the prompt argument `{argument}` is a string"));
            }
        }
    }
    let text = prompt_text(spec, &values);
    Ok(json!({
        "description": spec.description,
        "messages": [{
            "role": "user",
            "content": {"type": "text", "text": text}
        }]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_title_schema_and_annotations() {
        let tools = tool_definitions();
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(names.len(), TOOL_NAMES.len(), "{names:?}");
        for name in TOOL_NAMES {
            assert!(names.contains(name), "{name} missing from {names:?}");
        }
        for tool in &tools {
            let name = tool["name"].as_str().expect("a tool name");
            assert!(
                tool["title"].as_str().is_some_and(|t| !t.is_empty()),
                "{name}"
            );
            assert!(
                tool["description"]
                    .as_str()
                    .is_some_and(|text| text.len() > 20),
                "{name}"
            );
            assert_eq!(tool["inputSchema"]["type"], "object", "{name}");
            assert_eq!(tool["outputSchema"]["type"], "object", "{name}");
            assert_eq!(tool["outputSchema"]["properties"]["ok"]["type"], "boolean");
            assert_eq!(
                tool["outputSchema"]["properties"]["diagnostics"]["type"], "array",
                "{name}"
            );
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{name}");
            assert_eq!(tool["annotations"]["destructiveHint"], false, "{name}");
            assert_eq!(tool["annotations"]["idempotentHint"], true, "{name}");
            assert_eq!(tool["annotations"]["openWorldHint"], false, "{name}");
            assert!(
                tool["annotations"]["title"]
                    .as_str()
                    .is_some_and(|t| !t.is_empty()),
                "{name}"
            );
        }
    }

    #[test]
    fn resources_list_the_docs_models_types_and_diagnostics() {
        let resources = resource_definitions();
        let uris: Vec<&str> = resources
            .iter()
            .filter_map(|resource| resource["uri"].as_str())
            .collect();
        for uri in [
            "selagraph://docs/index",
            "selagraph://docs/core-1",
            "selagraph://docs/ext-change",
            "selagraph://docs/g5",
            "selagraph://models",
            "selagraph://models/rice",
            "selagraph://models/iso-standard",
            "selagraph://models/annotation",
            "selagraph://models/cham",
            "selagraph://types",
            "selagraph://diagnostics",
        ] {
            assert!(uris.contains(&uri), "{uri} missing from {uris:?}");
        }
        assert_eq!(
            uris.iter()
                .filter(|uri| uri.starts_with("selagraph://docs/"))
                .count(),
            SPEC_DOCS.len() + 1
        );
        for resource in &resources {
            assert!(resource["name"].as_str().is_some(), "{resource}");
            assert!(resource["title"].as_str().is_some(), "{resource}");
            assert!(resource["mimeType"].as_str().is_some(), "{resource}");
        }
    }

    #[test]
    fn resources_read_the_index_docs_models_types_and_diagnostics() {
        let index = read_resource("selagraph://docs/index").expect("the index reads");
        let text = index["contents"][0]["text"].as_str().expect("markdown");
        assert!(text.contains("Core I — The language"), "{text}");
        assert_eq!(index["contents"][0]["mimeType"], "text/markdown");

        let doc = read_resource("selagraph://docs/r3").expect("the doc reads");
        assert!(doc["contents"][0]["text"]
            .as_str()
            .expect("markdown")
            .contains("Diagnostics catalogue"));

        let models = read_resource("selagraph://models").expect("the models read");
        let models: Json =
            serde_json::from_str(models["contents"][0]["text"].as_str().expect("json"))
                .expect("the models resource is JSON");
        let names: Vec<&str> = models["modules"]
            .as_array()
            .expect("modules")
            .iter()
            .filter_map(|module| module["name"].as_str())
            .collect();
        for name in ["iso-standard", "rice", "annotation", "cham"] {
            assert!(names.contains(&name), "{name} missing from {names:?}");
        }

        let types = read_resource("selagraph://types").expect("the types read");
        let types: Json =
            serde_json::from_str(types["contents"][0]["text"].as_str().expect("json"))
                .expect("the types resource is JSON");
        assert!(types["types"]
            .as_array()
            .expect("types")
            .iter()
            .any(|entry| entry["type"] == "rice.sample"));

        let described = read_resource("selagraph://types/rice.sample").expect("the type reads");
        let described: Json =
            serde_json::from_str(described["contents"][0]["text"].as_str().expect("json"))
                .expect("the type resource is JSON");
        assert_eq!(described["type"], "rice.sample");
        assert_eq!(described["schema"]["title"], "rice.sample");

        assert!(read_resource("selagraph://types/no.such").is_err());
        assert!(read_resource("selagraph://nope").is_err());

        let diagnostics = read_resource("selagraph://diagnostics").expect("the catalogue reads");
        let diagnostics: Json =
            serde_json::from_str(diagnostics["contents"][0]["text"].as_str().expect("json"))
                .expect("the diagnostics resource is JSON");
        let codes: Vec<&str> = diagnostics["codes"]
            .as_array()
            .expect("codes")
            .iter()
            .filter_map(|entry| entry["code"].as_str())
            .collect();
        assert!(codes.contains(&"SG-Lex-001"), "{codes:?}");
        assert!(codes.contains(&"SG-Diff-003"), "{codes:?}");
        assert!(codes.len() > 50);

        let code = read_resource("selagraph://diagnostics/SG-Lex-001").expect("the code reads");
        let code: Json = serde_json::from_str(code["contents"][0]["text"].as_str().expect("json"))
            .expect("the code resource is JSON");
        assert!(code["messages"]["en"].as_str().is_some(), "{code}");
        assert!(code["messages"]["ja"].as_str().is_some(), "{code}");
        assert!(read_resource("selagraph://diagnostics/SG-Nope-000").is_err());
    }

    #[test]
    fn resource_templates_name_the_type_and_diagnostic_templates() {
        let templates = resource_templates();
        let uri_templates: Vec<&str> = templates
            .iter()
            .filter_map(|template| template["uriTemplate"].as_str())
            .collect();
        assert!(uri_templates.contains(&"selagraph://types/{type}"));
        assert!(uri_templates.contains(&"selagraph://diagnostics/{code}"));
    }

    #[test]
    fn prompts_list_and_get_every_workflow() {
        let prompts = prompt_definitions();
        let names: Vec<&str> = prompts
            .iter()
            .filter_map(|prompt| prompt["name"].as_str())
            .collect();
        for name in ["validate", "fix", "project", "convert", "protect", "review"] {
            assert!(names.contains(&name), "{name} missing from {names:?}");
        }
        for prompt in &prompts {
            let arguments = prompt["arguments"].as_array().expect("arguments");
            assert!(
                arguments
                    .iter()
                    .any(|argument| argument["name"] == "file" && argument["required"] == true),
                "{prompt}"
            );
        }
        let mut args = Map::new();
        args.insert("file".to_string(), json!("doc.sel"));
        let result = prompt_get("validate", &args).expect("validate resolves");
        let text = result["messages"][0]["content"]["text"]
            .as_str()
            .expect("prompt text");
        assert!(text.contains("doc.sel"), "{text}");
        assert!(text.contains("selagraph_check"), "{text}");

        let project = prompt_get("project", &args).expect("project resolves");
        assert!(project["messages"][0]["content"]["text"]
            .as_str()
            .expect("text")
            .contains("json"));

        let convert = prompt_get("convert", &args).expect("convert resolves");
        assert!(convert["messages"][0]["content"]["text"]
            .as_str()
            .expect("text")
            .contains("sel"));

        assert!(prompt_get("nope", &args).is_err());
        assert!(prompt_get("validate", &Map::new()).is_err());
        let mut bad = Map::new();
        bad.insert("file".to_string(), json!(7));
        assert!(prompt_get("validate", &bad).is_err());
    }
}
