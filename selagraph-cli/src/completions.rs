//! Shell completion scripts: `selagraph completions <bash|zsh|fish>`.
//!
//! The script completes the verbs of the command line and their flags. It is
//! generated from the verb table of the CLI, so a new verb or flag is added
//! beside the verb it belongs to.

use std::process::ExitCode;

/// A verb of the command line with the flags completions offer for it.
struct Verb {
    name: &'static str,
    description: &'static str,
    flags: &'static [Flag],
}

/// A flag of a verb: its long name and its description.
struct Flag {
    name: &'static str,
    description: &'static str,
}

const VERBS: &[Verb] = &[
    Verb {
        name: "parse",
        description: "print the parsed model graph as JSON",
        flags: &[],
    },
    Verb {
        name: "check",
        description: "validate documents against their loaded models",
        flags: &[
            Flag {
                name: "--format",
                description: "diagnostic format: text, json or sarif",
            },
            Flag {
                name: "--watch",
                description: "re-check when files change",
            },
        ],
    },
    Verb {
        name: "fmt",
        description: "write a document in its canonical form",
        flags: &[
            Flag {
                name: "--check",
                description: "verify the canonical form without writing",
            },
            Flag {
                name: "--diff",
                description: "print a unified diff of the changes",
            },
        ],
    },
    Verb {
        name: "diff",
        description: "compute the semantic diff of two documents",
        flags: &[
            Flag {
                name: "--format",
                description: "output format: text or json",
            },
            Flag {
                name: "--canonical",
                description: "print the canonical diff form",
            },
        ],
    },
    Verb {
        name: "merge",
        description: "three-way merge of two documents against a base",
        flags: &[
            Flag {
                name: "--out",
                description: "output file of the merged document",
            },
            Flag {
                name: "--format",
                description: "output format: text or json",
            },
            Flag {
                name: "--policy",
                description: "conflict policy: ours, theirs or both",
            },
        ],
    },
    Verb {
        name: "review",
        description: "list the review annotations of a document",
        flags: &[Flag {
            name: "--format",
            description: "output format: text or json",
        }],
    },
    Verb {
        name: "protect",
        description: "classify, protect, mute and sign a document (Extension 7)",
        flags: &[
            Flag {
                name: "--target",
                description: "projection target",
            },
            Flag {
                name: "--out",
                description: "output file of the protected document",
            },
            Flag {
                name: "--holder",
                description: "the active holder",
            },
            Flag {
                name: "--capability",
                description: "grant a capability to a holder (role=holder)",
            },
            Flag {
                name: "--key",
                description: "key material by name (name=material)",
            },
            Flag {
                name: "--now",
                description: "the evaluation instant",
            },
        ],
    },
    Verb {
        name: "verify-chain",
        description: "verify the chain anchors of a document",
        flags: &[
            Flag {
                name: "--key",
                description: "key material by name (name=material)",
            },
            Flag {
                name: "--holder",
                description: "the active holder",
            },
            Flag {
                name: "--capability",
                description: "grant a capability to a holder (role=holder)",
            },
            Flag {
                name: "--now",
                description: "the evaluation instant",
            },
        ],
    },
    Verb {
        name: "evaluate",
        description: "evaluate a document and print its graph",
        flags: &[],
    },
    Verb {
        name: "materialize",
        description: "project a document through a model's mappings",
        flags: &[
            Flag {
                name: "--to",
                description: "projection target",
            },
            Flag {
                name: "--view",
                description: "materialization view: full, protected or sanitized",
            },
            Flag {
                name: "--holder",
                description: "the active holder",
            },
            Flag {
                name: "--capability",
                description: "grant a capability to a holder (role=holder)",
            },
            Flag {
                name: "--key",
                description: "key material by name (name=material)",
            },
            Flag {
                name: "--now",
                description: "the evaluation instant",
            },
        ],
    },
    Verb {
        name: "project",
        description: "project a document to a target on standard output",
        flags: &[
            Flag {
                name: "--target",
                description: "projection target",
            },
            Flag {
                name: "--view",
                description: "materialization view: full, protected or sanitized",
            },
            Flag {
                name: "--holder",
                description: "the active holder",
            },
            Flag {
                name: "--capability",
                description: "grant a capability to a holder (role=holder)",
            },
            Flag {
                name: "--key",
                description: "key material by name (name=material)",
            },
            Flag {
                name: "--now",
                description: "the evaluation instant",
            },
        ],
    },
    Verb {
        name: "render",
        description: "render a document to a target",
        flags: &[
            Flag {
                name: "--target",
                description: "projection target",
            },
            Flag {
                name: "--out",
                description: "output directory",
            },
            Flag {
                name: "--watch",
                description: "re-render when the document changes",
            },
            Flag {
                name: "--source-map",
                description: "write the projection source map beside the output",
            },
            Flag {
                name: "--stream",
                description: "write the projected nodes in graph order as they are produced",
            },
            Flag {
                name: "--view",
                description: "materialization view: full, protected or sanitized",
            },
            Flag {
                name: "--holder",
                description: "the active holder",
            },
            Flag {
                name: "--capability",
                description: "grant a capability to a holder (role=holder)",
            },
            Flag {
                name: "--key",
                description: "key material by name (name=material)",
            },
            Flag {
                name: "--now",
                description: "the evaluation instant",
            },
        ],
    },
    Verb {
        name: "convert",
        description: "convert between surfaces",
        flags: &[
            Flag {
                name: "--from",
                description: "source surface",
            },
            Flag {
                name: "--to",
                description: "target surface",
            },
            Flag {
                name: "--out",
                description: "output file",
            },
            Flag {
                name: "--round-trip",
                description: "read the projection back and report graph differences",
            },
        ],
    },
    Verb {
        name: "matrix",
        description: "print the projection matrix of the loaded models",
        flags: &[],
    },
    Verb {
        name: "round-trip",
        description: "format, reparse and report every graph difference",
        flags: &[],
    },
    Verb {
        name: "lock",
        description: "resolve model imports and write selagraph.lock",
        flags: &[
            Flag {
                name: "--registry",
                description: "local model registry directory",
            },
            Flag {
                name: "--registry-url",
                description: "remote model registry base URL",
            },
            Flag {
                name: "--registry-cache",
                description: "content-addressed registry cache directory",
            },
            Flag {
                name: "--offline",
                description: "disable network access",
            },
        ],
    },
    Verb {
        name: "registry",
        description: "resolve models, verify the registry and inspect the cache",
        flags: &[
            Flag {
                name: "--registry",
                description: "local model registry directory",
            },
            Flag {
                name: "--registry-url",
                description: "remote model registry base URL",
            },
            Flag {
                name: "--registry-cache",
                description: "content-addressed registry cache directory",
            },
            Flag {
                name: "--offline",
                description: "disable network access",
            },
            Flag {
                name: "--base",
                description: "base directory of the document",
            },
        ],
    },
    Verb {
        name: "import",
        description: "parse canonical LML and print its canonical form",
        flags: &[
            Flag {
                name: "--json",
                description: "print the structured interchange report",
            },
            Flag {
                name: "--canonical",
                description: "print the canonical LML form",
            },
        ],
    },
    Verb {
        name: "export",
        description: "export a document, model or profile to canonical LML",
        flags: &[Flag {
            name: "--json",
            description: "include the fixed-point report",
        }],
    },
    Verb {
        name: "profile",
        description: "inspect and validate canonical LML profiles",
        flags: &[Flag {
            name: "--json",
            description: "print the profile report as JSON",
        }],
    },
    Verb {
        name: "evaluator",
        description: "delegate evaluation to an external evaluator",
        flags: &[
            Flag {
                name: "--provider",
                description: "semantics provider (primmel by default)",
            },
            Flag {
                name: "--root",
                description: "confine package paths to a directory (repeatable)",
            },
        ],
    },
    Verb {
        name: "test",
        description: "run the conformance suite",
        flags: &[
            Flag {
                name: "--conformance",
                description: "directory of the conformance suite",
            },
            Flag {
                name: "--class",
                description: "conformance class: reader, evaluator, validator, projector or engine",
            },
        ],
    },
    Verb {
        name: "lsp",
        description: "run the language server over stdin and stdout",
        flags: &[],
    },
    Verb {
        name: "mcp",
        description: "run the Model Context Protocol server over stdio",
        flags: &[Flag {
            name: "--root",
            description: "confine file, base, suite and import paths to a directory (repeatable)",
        }],
    },
    Verb {
        name: "repl",
        description: "evaluate expressions interactively",
        flags: &[],
    },
    Verb {
        name: "explain",
        description: "print the evaluation steps of an expression or slot",
        flags: &[
            Flag {
                name: "--expr",
                description: "the expression to evaluate",
            },
            Flag {
                name: "--slot",
                description: "the slot or node path to evaluate",
            },
        ],
    },
    Verb {
        name: "new",
        description: "scaffold a new Selagraph project",
        flags: &[Flag {
            name: "--model",
            description: "scaffold a sample LML model",
        }],
    },
    Verb {
        name: "completions",
        description: "print a shell completion script",
        flags: &[],
    },
    Verb {
        name: "help",
        description: "print the help of a verb",
        flags: &[],
    },
    Verb {
        name: "a11y",
        description: "automated accessibility conformance checks and the ACR report",
        flags: &[
            Flag {
                name: "--target",
                description: "accessibility target: html, svg, pdf, epub or all",
            },
            Flag {
                name: "--format",
                description: "report format: text, json or acr",
            },
            Flag {
                name: "--locale",
                description: "diagnostic locale tag",
            },
            Flag {
                name: "--root",
                description: "confine paths to a root directory",
            },
        ],
    },
    Verb {
        name: "l10n",
        description: "XLIFF 2.2 export/import, MF2 output and the localization guide",
        flags: &[
            Flag {
                name: "--src",
                description: "source locale tag of an XLIFF export",
            },
            Flag {
                name: "--locale",
                description: "locale tag of an MF2 bundle",
            },
            Flag {
                name: "--diagnostics",
                description: "export the diagnostic catalogue as MF2",
            },
            Flag {
                name: "--out",
                description: "write the output to a file",
            },
            Flag {
                name: "--root",
                description: "confine paths to a root directory",
            },
        ],
    },
    Verb {
        name: "provenance",
        description: "create and verify signed content provenance manifests",
        flags: &[
            Flag {
                name: "--target",
                description: "projection target of the manifest",
            },
            Flag {
                name: "--out",
                description: "write the projection to a file",
            },
            Flag {
                name: "--manifest",
                description: "write the manifest to a file",
            },
            Flag {
                name: "--sign-key",
                description: "sign the manifest with a private key file",
            },
            Flag {
                name: "--ai-used",
                description: "disclose AI use in the manifest",
            },
            Flag {
                name: "--ai-model",
                description: "disclose an AI model name",
            },
            Flag {
                name: "--ai-purpose",
                description: "disclose the purpose of AI use",
            },
            Flag {
                name: "--human-reviewed",
                description: "disclose that a human reviewed the output",
            },
            Flag {
                name: "--timestamp",
                description: "generation timestamp (RFC 3339 UTC)",
            },
            Flag {
                name: "--projection",
                description: "projection file to verify",
            },
            Flag {
                name: "--document",
                description: "source document to verify",
            },
            Flag {
                name: "--public-key",
                description: "public key file to verify the signature",
            },
            Flag {
                name: "--root",
                description: "confine paths to a root directory",
            },
        ],
    },
];

/// The completion script of a shell, or `None` for a shell this tool does not
/// serve.
pub fn script(shell: &str) -> Option<String> {
    match shell {
        "bash" => Some(bash()),
        "zsh" => Some(zsh()),
        "fish" => Some(fish()),
        _ => None,
    }
}

/// Print the completion script of `args[0]`: `selagraph completions <shell>`.
pub fn run(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph completions <bash|zsh|fish>";
    let [shell] = args else {
        return crate::usage(USAGE);
    };
    match script(shell) {
        Some(script) => {
            print!("{script}");
            ExitCode::from(0)
        }
        None => {
            eprintln!("selagraph completions: unknown shell `{shell}`");
            crate::usage(USAGE)
        }
    }
}

fn verb_names() -> String {
    VERBS
        .iter()
        .map(|verb| verb.name)
        .collect::<Vec<_>>()
        .join(" ")
}

fn zsh_escape(text: &str) -> String {
    text.replace('\'', "'\\''")
}

fn bash() -> String {
    let mut out = String::new();
    out.push_str("# bash completion for the selagraph command line\n");
    out.push_str("_selagraph() {\n");
    out.push_str("    local cur verb\n");
    out.push_str("    COMPREPLY=()\n");
    out.push_str("    cur=\"${COMP_WORDS[COMP_CWORD]}\"\n");
    out.push_str("    if [ \"$COMP_CWORD\" -eq 1 ]; then\n");
    out.push_str(&format!(
        "        COMPREPLY=( $(compgen -W \"--help --version {}\" -- \"$cur\") )\n",
        verb_names()
    ));
    out.push_str("        return 0\n");
    out.push_str("    fi\n");
    out.push_str("    verb=\"${COMP_WORDS[1]}\"\n");
    out.push_str("    case \"$verb\" in\n");
    for verb in VERBS {
        let flags: Vec<&str> = verb
            .flags
            .iter()
            .map(|flag| flag.name)
            .chain(std::iter::once("--help"))
            .collect();
        out.push_str(&format!("        {})\n", verb.name));
        out.push_str(&format!(
            "            COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") )\n",
            flags.join(" ")
        ));
        out.push_str("            ;;\n");
    }
    out.push_str("        *)\n            COMPREPLY=()\n            ;;\n");
    out.push_str("    esac\n");
    out.push_str("}\n");
    out.push_str("complete -F _selagraph selagraph\n");
    out
}

fn zsh() -> String {
    let mut out = String::new();
    out.push_str("#compdef selagraph\n\n");
    out.push_str("_selagraph() {\n");
    out.push_str("    local -a verbs\n");
    out.push_str("    verbs=(\n");
    for verb in VERBS {
        out.push_str(&format!(
            "        '{}:{}'\n",
            verb.name,
            zsh_escape(verb.description)
        ));
    }
    out.push_str("    )\n");
    out.push_str("    if (( CURRENT == 2 )); then\n");
    out.push_str("        _describe 'verb' verbs\n");
    out.push_str("        return\n");
    out.push_str("    fi\n");
    out.push_str("    case \"$words[2]\" in\n");
    for verb in VERBS {
        let mut arguments: Vec<String> = verb
            .flags
            .iter()
            .map(|flag| format!("'{}[{}]'", flag.name, zsh_escape(flag.description)))
            .collect();
        arguments.push("'--help[print the usage of the verb]'".to_string());
        out.push_str(&format!("        {})\n", verb.name));
        out.push_str(&format!(
            "            _arguments {} '*:file:_files'\n",
            arguments.join(" ")
        ));
        out.push_str("            ;;\n");
    }
    out.push_str("        *)\n            _files\n            ;;\n");
    out.push_str("    esac\n");
    out.push_str("}\n\n");
    out.push_str("_selagraph \"$@\"\n");
    out
}

fn fish() -> String {
    let mut out = String::new();
    out.push_str("# fish completion for the selagraph command line\n");
    out.push_str("complete -c selagraph -f\n");
    out.push_str("complete -c selagraph -s h -l help -d 'Print the help'\n");
    out.push_str("complete -c selagraph -s V -l version -d 'Print the version'\n");
    for verb in VERBS {
        out.push_str(&format!(
            "complete -c selagraph -n '__fish_use_subcommand' -a {} -d '{}'\n",
            verb.name,
            zsh_escape(verb.description)
        ));
    }
    for verb in VERBS {
        for flag in verb.flags {
            out.push_str(&format!(
                "complete -c selagraph -n '__fish_seen_subcommand_from {}' -l {} -d '{}'\n",
                verb.name,
                flag.name.trim_start_matches("--"),
                zsh_escape(flag.description)
            ));
        }
        out.push_str(&format!(
            "complete -c selagraph -n '__fish_seen_subcommand_from {}' -l help -d 'Print the usage of the verb'\n",
            verb.name
        ));
    }
    out.push_str(
        "complete -c selagraph -n '__fish_seen_subcommand_from completions' -a 'bash zsh fish'\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cli_verb_has_a_completion_entry() {
        let mut names: Vec<&str> = VERBS.iter().map(|verb| verb.name).collect();
        names.sort_unstable();
        let mut cli = crate::VERBS.to_vec();
        cli.sort_unstable();
        assert_eq!(names, cli);
    }

    #[test]
    fn the_scripts_name_the_verbs_and_their_flags() {
        for shell in ["bash", "zsh", "fish"] {
            let script = script(shell).expect("the shell is served");
            for token in ["check", "fmt", "explain", "mcp", "repl", "completions"] {
                assert!(script.contains(token), "{shell} misses {token}");
            }
            for flag in ["format", "diff", "watch", "expr", "slot", "model"] {
                assert!(script.contains(flag), "{shell} misses {flag}");
            }
        }
        assert!(bash().contains("complete -F _selagraph selagraph"));
        assert!(zsh().starts_with("#compdef selagraph"));
        assert!(fish().contains("__fish_use_subcommand"));
        assert!(script("powershell").is_none());
    }
}
