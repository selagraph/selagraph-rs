//! The external evaluator boundary (selagraph/selagraph-rs#164).

use std::fs;
use std::path::PathBuf;

#[cfg(unix)]
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use selagraph::evaluator::{
    self, EvaluatorAdapter, EvaluatorQuery, EvaluatorRequest, EVALUATOR_ENV, PRIMMEL_EVALUATOR_ENV,
};
use selagraph::profile::{PRIMMEL_EVALUATOR, SELM_EVALUATOR};

static NEXT: AtomicUsize = AtomicUsize::new(0);
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(name: &str) -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "selagraph-evaluator-{}-{name}-{id}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("the temp dir creates");
    dir
}

#[cfg(unix)]
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, body).expect("the script writes");
    let mut permissions = fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).expect("permissions set");
    path
}

const SOURCE: &str = "lml \"1.0\"\n\nprimmel::Requirement \"r1\" {\n  title = \"Must hold\"\n}\n";

#[cfg(unix)]
#[test]
fn a_structured_evaluator_result_carries_results_and_provenance() {
    let dir = temp_dir("ok");
    let program = script(
        &dir,
        "fake-primmel",
        "#!/bin/sh\ncat > /dev/null\nprintf '%s' '{\"ok\":true,\"provider\":\"primmel-test\",\"verdict\":\"pass\",\"results\":{\"verdict\":\"pass\",\"coverage\":1.0},\"diagnostics\":[{\"code\":\"PRIMMEL-OK\",\"message\":\"the requirement passed\",\"path\":\"r1\"}]}'\n",
    );
    let package = dir.join("package.lml");
    fs::write(&package, SOURCE).expect("package writes");
    let adapter = EvaluatorAdapter {
        provider: PRIMMEL_EVALUATOR.to_string(),
        program: Some(program),
        roots: vec![dir.clone()],
        timeout: Duration::from_secs(5),
    };
    let outcome = adapter.invoke(&EvaluatorRequest {
        provider: PRIMMEL_EVALUATOR.to_string(),
        query: EvaluatorQuery::Check.as_str().to_string(),
        source: SOURCE.to_string(),
        subject: Some("r1".to_string()),
        path: Some(package),
        roots: vec![dir.clone()],
    });
    assert!(outcome.ok, "{}", outcome.to_json());
    assert_eq!(outcome.status, "ok");
    assert_eq!(outcome.provider, "primmel-test");
    assert_eq!(outcome.results["verdict"], "pass");
    assert_eq!(outcome.results["coverage"], 1.0);
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].code, "PRIMMEL-OK");
    assert_eq!(outcome.provenance.exit_code, Some(0));
    assert!(outcome.provenance.source_hash.is_some());
    assert!(outcome.provenance.program.is_some());
    let json = outcome.to_json();
    assert_eq!(json["provenance"]["protocol"], "selagraph-evaluator/1");
    assert_eq!(json["results"]["verdict"], "pass");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn an_evaluator_failure_is_structured_and_fabricates_no_verdict() {
    let dir = temp_dir("fail");
    let program = script(
        &dir,
        "fail-primmel",
        "#!/bin/sh\ncat > /dev/null\necho boom >&2\nexit 3\n",
    );
    let adapter = EvaluatorAdapter {
        provider: PRIMMEL_EVALUATOR.to_string(),
        program: Some(program),
        roots: Vec::new(),
        timeout: Duration::from_secs(5),
    };
    let outcome = adapter.check(EvaluatorQuery::Verdict, SOURCE);
    assert!(!outcome.ok);
    assert_eq!(outcome.status, "error");
    assert!(outcome.results.is_null(), "no fabricated verdict");
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Evaluator-002"),
        "{:?}",
        outcome.diagnostics
    );
    assert_eq!(outcome.provenance.exit_code, Some(3));

    let invalid = script(
        &dir,
        "garbage-primmel",
        "#!/bin/sh\ncat > /dev/null\nprintf 'not json'\n",
    );
    let adapter = EvaluatorAdapter {
        provider: PRIMMEL_EVALUATOR.to_string(),
        program: Some(invalid),
        roots: Vec::new(),
        timeout: Duration::from_secs(5),
    };
    let outcome = adapter.check(EvaluatorQuery::Check, SOURCE);
    assert!(!outcome.ok);
    assert!(outcome.results.is_null());
    assert_eq!(outcome.diagnostics[0].code, "SG-Evaluator-002");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_unavailable_evaluator_is_degraded_with_sg_evaluator_001() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    std::env::remove_var(EVALUATOR_ENV);
    std::env::remove_var(PRIMMEL_EVALUATOR_ENV);
    let adapter = EvaluatorAdapter {
        provider: "external:unconfigured".to_string(),
        program: None,
        roots: Vec::new(),
        timeout: Duration::from_secs(5),
    };
    let outcome = adapter.check(EvaluatorQuery::Check, SOURCE);
    assert!(!outcome.ok);
    assert_eq!(outcome.status, "degraded");
    assert!(outcome.results.is_null());
    assert_eq!(outcome.diagnostics[0].code, "SG-Evaluator-001");
    assert!(outcome.diagnostics[0].message.contains("unavailable"));
    let capabilities = adapter.capabilities();
    assert_eq!(capabilities["available"], false);
    assert_eq!(capabilities["degraded_diagnostic"], "SG-Evaluator-001");
    assert_eq!(capabilities["delegated"], true);
}

#[test]
fn paths_outside_the_configured_roots_are_refused() {
    let dir = temp_dir("confine");
    let outside = dir.join("outside.lml");
    fs::write(&outside, SOURCE).expect("file writes");
    let root = dir.join("root");
    fs::create_dir_all(&root).expect("root creates");
    let adapter = EvaluatorAdapter {
        provider: "external:unconfigured".to_string(),
        program: None,
        roots: vec![root.clone()],
        timeout: Duration::from_secs(5),
    };
    let outcome = adapter.invoke(&EvaluatorRequest {
        provider: adapter.provider.clone(),
        query: EvaluatorQuery::Check.as_str().to_string(),
        source: SOURCE.to_string(),
        subject: None,
        path: Some(outside.clone()),
        roots: vec![root.clone()],
    });
    assert!(!outcome.ok);
    assert_eq!(outcome.status, "error");
    assert_eq!(outcome.diagnostics[0].code, "SG-Evaluator-003");
    // An empty root set refuses every path.
    assert!(evaluator::confinement_violation(&outside, &[]).is_some());
    assert!(evaluator::confinement_violation(&root.join("x.lml"), &[root]).is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_native_selagraph_evaluator_has_no_external_adapter() {
    let adapter = EvaluatorAdapter {
        provider: SELM_EVALUATOR.to_string(),
        program: None,
        roots: Vec::new(),
        timeout: Duration::from_secs(5),
    };
    let outcome = adapter.check(EvaluatorQuery::Check, SOURCE);
    assert!(!outcome.ok);
    assert_eq!(outcome.diagnostics[0].code, "SG-Evaluator-002");
    let capabilities = adapter.capabilities();
    assert_eq!(capabilities["native"], true);
    assert_eq!(capabilities["available"], true);
}

#[test]
fn capability_negotiation_declares_the_protocol_and_queries() {
    let adapter = EvaluatorAdapter {
        provider: PRIMMEL_EVALUATOR.to_string(),
        program: None,
        roots: Vec::new(),
        timeout: Duration::from_secs(5),
    };
    let capabilities = adapter.capabilities();
    assert_eq!(capabilities["protocol"], "selagraph-evaluator/1");
    let queries = capabilities["queries"].as_array().expect("queries");
    for query in ["check", "coverage", "verdict", "evaluate"] {
        assert!(queries.iter().any(|item| item == query), "{capabilities}");
    }
    assert_eq!(capabilities["delegated"], true);
    assert_eq!(capabilities["native"], false);
    assert_eq!(EvaluatorQuery::parse("check"), Some(EvaluatorQuery::Check));
    assert_eq!(EvaluatorQuery::parse("nope"), None);
}

#[test]
fn the_primmel_canary_is_skipped_when_primmel_is_unavailable() {
    let Some(program) = evaluator::configured_program(PRIMMEL_EVALUATOR) else {
        eprintln!("skip: the Primmel evaluator is unavailable");
        return;
    };
    let adapter = EvaluatorAdapter {
        provider: PRIMMEL_EVALUATOR.to_string(),
        program: Some(program),
        roots: Vec::new(),
        timeout: Duration::from_secs(10),
    };
    let outcome = adapter.check(EvaluatorQuery::Check, SOURCE);
    // A real Primmel kernel may accept or reject the canary package; what it
    // must never do is fabricate success on a missing program.
    assert!(
        outcome.status == "ok" || outcome.status == "error",
        "{}",
        outcome.to_json()
    );
}
