//! The `selagraph registry` verb and the global registry options
//! (selagraph/selagraph-rs#186).
//!
//! The global options `--registry <dir>`, `--registry-url <url>`,
//! `--registry-cache <dir>` and `--offline` apply to every verb (before or
//! after the verb name) and override the `SELAGRAPH_REGISTRY`,
//! `SELAGRAPH_REGISTRY_URL`, `SELAGRAPH_REGISTRY_CACHE` and
//! `SELAGRAPH_OFFLINE` environment variables. The `registry` verb exposes the
//! remote/default lookup, cache and verification:
//!
//! * `selagraph registry resolve <module[@constraint]> [--base <dir>]` —
//!   resolve a model through the configured registry and print the
//!   resolution report;
//! * `selagraph registry verify [module[@constraint]] [--base <dir>]` —
//!   verify the index, the transparency record and (where named) a model;
//! * `selagraph registry cache` — list the content-addressed cache and report
//!   corrupt entries;
//! * `selagraph registry info` — print the effective registry configuration.

use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{json, Value as Json};

use selagraph::core::Diagnostic;
use selagraph::registry::{self, RegistryConfig};

use crate::output::diagnostic_json;

/// The global registry options extracted from the command line.
#[derive(Debug, Clone, Default)]
pub struct RegistryOptions {
    pub local: Option<PathBuf>,
    pub url: Option<String>,
    pub cache_dir: Option<PathBuf>,
    pub offline: Option<bool>,
}

impl RegistryOptions {
    /// The configuration these options name over the environment.
    pub fn config(&self) -> RegistryConfig {
        RegistryConfig::from_env().with_overrides(
            self.local.clone(),
            self.url.clone(),
            self.cache_dir.clone(),
            self.offline,
        )
    }
}

/// Extract the global registry options from `args`, returning the options and
/// the remaining arguments.
pub fn extract(args: &[String]) -> Result<(RegistryOptions, Vec<String>), String> {
    let mut options = RegistryOptions::default();
    let mut rest = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--registry" {
            let Some(value) = args.get(index + 1) else {
                return Err("--registry needs a directory".to_string());
            };
            options.local = Some(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--registry=") {
            options.local = Some(PathBuf::from(value));
            index += 1;
        } else if argument == "--registry-url" {
            let Some(value) = args.get(index + 1) else {
                return Err("--registry-url needs a URL".to_string());
            };
            options.url = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--registry-url=") {
            options.url = Some(value.to_string());
            index += 1;
        } else if argument == "--registry-cache" {
            let Some(value) = args.get(index + 1) else {
                return Err("--registry-cache needs a directory".to_string());
            };
            options.cache_dir = Some(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--registry-cache=") {
            options.cache_dir = Some(PathBuf::from(value));
            index += 1;
        } else if argument == "--offline" {
            options.offline = Some(true);
            index += 1;
        } else {
            rest.push(args[index].clone());
            index += 1;
        }
    }
    Ok((options, rest))
}

/// Install the extracted options as the process-wide registry configuration.
pub fn install(options: &RegistryOptions) {
    registry::install_config(options.config());
}

fn failure(file: &str, diagnostics: &[Diagnostic]) -> ExitCode {
    let payload = json!({
        "ok": false,
        "diagnostics": diagnostics
            .iter()
            .map(|diagnostic| diagnostic_json(file, diagnostic))
            .collect::<Vec<Json>>(),
    });
    println!("{payload}");
    ExitCode::from(1)
}

fn parse_module_spec(spec: &str) -> Result<(String, Option<String>), String> {
    match spec.split_once('@') {
        Some((module, version)) if !module.is_empty() && !version.is_empty() => {
            Ok((module.to_string(), Some(version.to_string())))
        }
        Some(_) => Err(format!(
            "`{spec}` is not a module name with an optional @version constraint"
        )),
        None if !spec.is_empty() => Ok((spec.to_string(), None)),
        None => Err("the module name is empty".to_string()),
    }
}

fn option_value(args: &[String], name: &str) -> Result<Option<String>, String> {
    let mut value = None;
    let mut index = 0usize;
    while index < args.len() {
        if args[index] == name {
            let Some(next) = args.get(index + 1) else {
                return Err(format!("{name} needs a value"));
            };
            value = Some(next.clone());
            index += 2;
        } else if let Some(stripped) = args[index].strip_prefix(&format!("{name}=")) {
            value = Some(stripped.to_string());
            index += 1;
        } else {
            index += 1;
        }
    }
    Ok(value)
}

fn positional(args: &[String], known: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if known.contains(&argument) {
            index += 2;
        } else if known
            .iter()
            .any(|name| argument.starts_with(&format!("{name}=")))
        {
            index += 1;
        } else if argument.starts_with("--") {
            index += 1;
        } else {
            out.push(argument.to_string());
            index += 1;
        }
    }
    out
}

/// Run the `registry` verb: `resolve`, `verify`, `cache` or `info`.
pub fn run(args: &[String]) -> ExitCode {
    const USAGE: &str = "usage: selagraph registry <resolve|verify|cache|info> [args]";
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match command {
        "resolve" => run_resolve(&args[1..]),
        "verify" => run_verify(&args[1..]),
        "cache" => run_cache(&args[1..]),
        "info" => run_info(),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run_resolve(args: &[String]) -> ExitCode {
    const USAGE: &str = "usage: selagraph registry resolve <module[@constraint]> [--base <dir>]";
    let base_option = match option_value(args, "--base") {
        Ok(value) => value,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let values = positional(args, &["--base"]);
    if values.len() != 1 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let (module, constraint) = match parse_module_spec(&values[0]) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let base = base_option.unwrap_or_else(|| ".".to_string());
    let base = PathBuf::from(base);
    if let Err(diagnostic) = crate::confinement::check_path(&base, "base") {
        return failure(&values[0], &[diagnostic]);
    }
    let config = registry::effective_config();
    let mut diagnostics = Vec::new();
    let lock = registry::read_lockfile_for(Some(&base), &mut diagnostics);
    if !diagnostics.is_empty() {
        return failure(&values[0], &diagnostics);
    }
    match registry::resolve_module_with_config(
        &module,
        constraint.as_deref(),
        Some(&base),
        &lock,
        &config,
    ) {
        Ok(resolution) => {
            let mut payload = registry::resolution_json(&resolution);
            if let Some(object) = payload.as_object_mut() {
                object.insert("ok".to_string(), json!(true));
            }
            println!("{payload}");
            ExitCode::from(0)
        }
        Err(diagnostic) => failure(&values[0], &[diagnostic]),
    }
}

fn run_verify(args: &[String]) -> ExitCode {
    const USAGE: &str = "usage: selagraph registry verify [module[@constraint]] [--base <dir>]";
    let base_option = match option_value(args, "--base") {
        Ok(value) => value,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let values = positional(args, &["--base"]);
    if values.len() > 1 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let (module, constraint) = match values.first() {
        Some(spec) => match parse_module_spec(spec) {
            Ok(parsed) => parsed,
            Err(message) => {
                eprintln!("{message}");
                return ExitCode::from(2);
            }
        },
        None => (String::new(), None),
    };
    let base = base_option.unwrap_or_else(|| ".".to_string());
    let base = PathBuf::from(base);
    let config = registry::effective_config();
    let module_option = (!module.is_empty()).then_some(module.as_str());
    let file = values.first().map(String::as_str).unwrap_or("registry");
    match registry::verify_registry(module_option, constraint.as_deref(), Some(&base), &config) {
        Ok(report) => {
            println!(
                "{}",
                json!({
                    "ok": true,
                    "verification": registry::verification_json(&report),
                })
            );
            ExitCode::from(0)
        }
        Err(diagnostic) => failure(file, &[diagnostic]),
    }
}

fn run_cache(args: &[String]) -> ExitCode {
    let values = positional(args, &[]);
    if !values.is_empty() {
        eprintln!("usage: selagraph registry cache");
        return ExitCode::from(2);
    }
    let config = registry::effective_config();
    let report = registry::cache_report(&config);
    let ok = report.corrupt.is_empty();
    println!(
        "{}",
        json!({
            "ok": ok,
            "cache": registry::cache_report_json(&report),
        })
    );
    if ok {
        ExitCode::from(0)
    } else {
        ExitCode::from(1)
    }
}

fn run_info() -> ExitCode {
    let config = registry::effective_config();
    println!(
        "{}",
        json!({
            "ok": true,
            "config": config.to_json(),
        })
    );
    ExitCode::from(0)
}
