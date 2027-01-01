//! Integration tests of the `selagraph` command line verbs (Selagraph G5).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempDocument {
    directory: PathBuf,
    path: PathBuf,
}

impl TempDocument {
    fn new(name: &str, source: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let directory = std::env::temp_dir().join(format!(
            "selagraph-cli-test-{}-{name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).expect("the temporary directory creates");
        let path = directory.join(format!("{name}.sel"));
        fs::write(&path, source).expect("the document writes");
        TempDocument { directory, path }
    }
}

impl Drop for TempDocument {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args(args)
        .output()
        .expect("the selagraph binary runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn version_and_help_answer() {
    let version = run(&["--version"]);
    assert_eq!(version.status.code(), Some(0));
    assert!(stdout(&version).starts_with("selagraph "));

    // The C ABI major is reported independently of the release version and
    // matches the macro of the header and the engine crate's constant.
    let abi = run(&["--abi-version"]);
    assert_eq!(abi.status.code(), Some(0));
    assert_eq!(stdout(&abi).trim(), selagraph::ABI_VERSION.to_string());
    assert_eq!(stdout(&abi).trim(), "1");
    let header = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../selagraph-ffi/include/selagraph.h"
    ))
    .expect("the C ABI header reads");
    let macro_line = header
        .lines()
        .find(|line| line.trim().starts_with("#define SELAGRAPH_ABI_VERSION "))
        .expect("the header declares SELAGRAPH_ABI_VERSION");
    assert_eq!(
        macro_line.split_whitespace().last().unwrap(),
        stdout(&abi).trim()
    );

    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    let text = stdout(&help);
    for verb in ["check", "fmt", "evaluate", "materialize", "lock", "test"] {
        assert!(text.contains(verb), "help misses {verb}: {text}");
    }
    assert!(
        text.contains("--abi-version"),
        "help misses --abi-version: {text}"
    );
}

#[test]
fn check_accepts_a_clean_document() {
    let document = TempDocument::new("clean", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
}

#[test]
fn check_reports_diagnostics_and_exits_one() {
    let document = TempDocument::new("broken", "{\ntype: note\n");
    let output = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout(&output).contains("SG-Lex-002"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn fmt_prints_the_canonical_form() {
    let document = TempDocument::new("messy", "~~   Scope\ntype:iso-standard.section.scope\n");
    let output = run(&["fmt", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "~~ Scope\ntype: iso-standard.section.scope\n"
    );
}

#[test]
fn fmt_check_reports_an_unformatted_document() {
    let messy = TempDocument::new("messy", "~~   Scope\ntype:iso-standard.section.scope\n");
    let output = run(&["fmt", "--check", messy.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout(&output).contains("not formatted"),
        "{}",
        stdout(&output)
    );

    let formatted = TempDocument::new("formatted", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&["fmt", formatted.path.to_str().unwrap(), "--check"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
}

#[test]
fn fmt_check_walks_a_directory() {
    let document = TempDocument::new("messy", "~~   Scope\ntype:iso-standard.section.scope\n");
    let output = run(&["fmt", "--check", document.directory.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout(&output).contains("not formatted"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn parse_prints_the_model_graph() {
    let document = TempDocument::new("parse", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&["parse", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.starts_with("{\"type\":\"document\""), "{text}");
    assert!(
        text.contains("\"type\":\"iso-standard.section.scope\""),
        "{text}"
    );
}

#[test]
fn parse_reports_the_diagnostics_of_a_broken_document() {
    let document = TempDocument::new("parse-broken", "{\ntype: note\n");
    let output = run(&["parse", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("SG-Lex-002"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn project_prints_the_target_to_stdout() {
    let document = TempDocument::new("project", "~~ Scope\ntype: iso-standard.section.scope\n");
    let with_flag = run(&[
        "project",
        document.path.to_str().unwrap(),
        "--target",
        "json",
    ]);
    assert_eq!(with_flag.status.code(), Some(0), "{}", stderr(&with_flag));
    assert!(
        stdout(&with_flag).contains("iso-standard.section.scope"),
        "{}",
        stdout(&with_flag)
    );

    let positional = run(&["project", document.path.to_str().unwrap(), "json"]);
    assert_eq!(positional.status.code(), Some(0), "{}", stderr(&positional));
    assert_eq!(stdout(&with_flag), stdout(&positional));

    let unknown = run(&[
        "project",
        document.path.to_str().unwrap(),
        "--target",
        "nope",
    ]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(
        stderr(&unknown).contains("SG-Unresolved-006"),
        "{}",
        stderr(&unknown)
    );
}

#[test]
fn project_writes_binary_epub_bytes_exactly() {
    let document = TempDocument::new("epub", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&[
        "project",
        document.path.to_str().unwrap(),
        "--target",
        "epub",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        &output.stdout[..4],
        &[0x50, 0x4b, 0x03, 0x04],
        "an EPUB is a ZIP archive"
    );
    assert!(output
        .stdout
        .windows(b"application/epub+zip".len())
        .any(|window| window == b"application/epub+zip"));
    // No newline is appended to binary output: the end-of-central-directory
    // record is the last 22 bytes of the exact projection bytes.
    let end = &output.stdout[output.stdout.len() - 22..];
    assert_eq!(&end[..4], &[0x50, 0x4b, 0x05, 0x06]);

    let rendered = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "epub",
    ]);
    assert_eq!(rendered.status.code(), Some(0), "{}", stderr(&rendered));
    assert_eq!(rendered.stdout, output.stdout);
}

#[test]
fn evaluate_prints_the_evaluated_graph() {
    let document = TempDocument::new(
        "evaluate",
        "~~ Scope\ntype: iso-standard.section.scope\n\nThere are { count(sections) } sections.\n",
    );
    let output = run(&["evaluate", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.starts_with("{\"type\":\"document\""), "{text}");
    assert!(text.contains("There are 1 sections."), "{text}");
}

#[test]
fn materialize_projects_the_graph() {
    let document = TempDocument::new(
        "materialize",
        "~~ Scope\ntype: iso-standard.section.scope\n",
    );
    let with_flag = run(&[
        "materialize",
        document.path.to_str().unwrap(),
        "--to",
        "json",
    ]);
    assert_eq!(with_flag.status.code(), Some(0), "{}", stderr(&with_flag));
    assert!(
        stdout(&with_flag).contains("iso-standard.section.scope"),
        "{}",
        stdout(&with_flag)
    );

    let positional = run(&["materialize", document.path.to_str().unwrap(), "json"]);
    assert_eq!(positional.status.code(), Some(0), "{}", stderr(&positional));
    assert_eq!(stdout(&with_flag), stdout(&positional));

    let unknown = run(&[
        "materialize",
        document.path.to_str().unwrap(),
        "--to",
        "nope",
    ]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(
        stderr(&unknown).contains("SG-Unresolved-006"),
        "{}",
        stderr(&unknown)
    );
}

#[test]
fn render_writes_the_target_into_the_out_directory() {
    let document = TempDocument::new("render", "~~ Scope\ntype: iso-standard.section.scope\n");
    let out = document.directory.join("out");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "json",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let rendered =
        fs::read_to_string(out.join("render.json")).expect("the rendered file is written");
    assert!(
        rendered.contains("iso-standard.section.scope"),
        "{rendered}"
    );
}

#[test]
fn render_prints_the_target_to_stdout() {
    let document = TempDocument::new("render", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "text",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("iso-standard.section.scope"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn render_stream_writes_the_batch_projection_bytes() {
    // The streamed chunks are the nodes of the graph in graph order; their
    // concatenation is the output of the batch projection (Core II,
    // *Incremental and streaming evaluation*).
    let document = TempDocument::new(
        "render-stream",
        "~~ Scope\ntype: iso-standard.section.scope\n\nRice is a grain.\n\n* First item\n* Second item\n\n~~ Terms\ntype: iso-standard.section.terms\n\nA term.\n",
    );
    let path = document.path.to_str().unwrap();
    for target in ["text", "html", "json"] {
        let batch = run(&["render", path, "--target", target]);
        let streamed = run(&["render", path, "--target", target, "--stream"]);
        assert_eq!(
            streamed.status.code(),
            Some(0),
            "{target}: {}",
            stderr(&streamed)
        );
        assert_eq!(stdout(&batch), stdout(&streamed), "{target}");
        assert!(
            stdout(&streamed).contains("iso-standard.section.terms"),
            "{target}"
        );
    }
    let html = stdout(&run(&["render", path, "--target", "html", "--stream"]));
    assert!(html.starts_with("<!DOCTYPE html>\n"), "{html}");
    assert!(html.ends_with("</main>\n</body>\n</html>\n"), "{html}");
}

#[test]
fn render_stream_writes_the_target_into_the_out_directory() {
    let document = TempDocument::new(
        "render-stream-out",
        "~~ Scope\ntype: iso-standard.section.scope\n\nRice is a grain.\n",
    );
    let path = document.path.to_str().unwrap();
    let batch_out = document.directory.join("batch");
    let stream_out = document.directory.join("stream");
    let batch = run(&[
        "render",
        path,
        "--target",
        "html",
        "--out",
        batch_out.to_str().unwrap(),
    ]);
    let streamed = run(&[
        "render",
        path,
        "--target",
        "html",
        "--out",
        stream_out.to_str().unwrap(),
        "--stream",
    ]);
    assert_eq!(batch.status.code(), Some(0), "{}", stderr(&batch));
    assert_eq!(streamed.status.code(), Some(0), "{}", stderr(&streamed));
    assert!(
        stdout(&streamed).contains("render-stream-out.html"),
        "{}",
        stdout(&streamed)
    );
    let batch_html = fs::read_to_string(batch_out.join("render-stream-out.html"))
        .expect("the batch output is written");
    let stream_html = fs::read_to_string(stream_out.join("render-stream-out.html"))
        .expect("the streamed output is written");
    assert_eq!(batch_html, stream_html);
}

#[test]
fn render_stream_cannot_be_combined_with_the_source_map() {
    let document = TempDocument::new("render-stream-map", "~~ Scope\n");
    let out = document.directory.join("out");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--out",
        out.to_str().unwrap(),
        "--stream",
        "--source-map",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("--stream cannot be combined with --source-map"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn render_reports_an_unknown_target() {
    let document = TempDocument::new("render", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "nope",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("SG-Unresolved-006"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn render_writes_the_html_target_into_the_out_directory() {
    let document = TempDocument::new(
        "render",
        "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n\n{\ntype: raw\ntarget: html\n\n<span>ready</span>\n}\n",
    );
    let out = document.directory.join("out");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stderr(&output).is_empty(),
        "html carries the whole graph: {}",
        stderr(&output)
    );
    let rendered =
        fs::read_to_string(out.join("render.html")).expect("the rendered file is written");
    assert!(rendered.starts_with("<!DOCTYPE html>\n"), "{rendered}");
    assert!(
        rendered.contains("<h1 lang=\"en\">Scope</h1>"),
        "{rendered}"
    );
    assert!(
        rendered.contains("<p lang=\"en\">Rice is a grain.</p>"),
        "{rendered}"
    );
    assert!(rendered.contains("<span>ready</span>"), "{rendered}");
}

#[test]
fn render_source_map_writes_a_deterministic_map_beside_the_output() {
    let source = "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n\n{\ntype: table\nheader-rows: 1\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n";
    let document = TempDocument::new("render", source);
    for (target, extension) in [("html", "html"), ("text", "txt"), ("svg", "svg")] {
        let out = document.directory.join(format!("out-{target}"));
        let output = run(&[
            "render",
            document.path.to_str().unwrap(),
            "--target",
            target,
            "--out",
            out.to_str().unwrap(),
            "--source-map",
        ]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{target}: {}",
            stderr(&output)
        );
        let rendered = fs::read_to_string(out.join(format!("render.{extension}")))
            .expect("the rendered file is written");
        let map_text = fs::read_to_string(out.join(format!("render.{extension}.map.json")))
            .expect("the source map is written beside the output");
        let map: serde_json::Value = serde_json::from_str(&map_text).expect("the map is JSON");
        assert_eq!(map["target"], *target);
        let entries = map["entries"].as_array().expect("the map has entries");
        assert!(!entries.is_empty(), "{target}: the map has entries");
        for entry in entries {
            let span = &entry["source"]["span"];
            let start = span["start"].as_u64().expect("a span start") as usize;
            let end = span["end"].as_u64().expect("a span end") as usize;
            assert!(start < end && end <= source.len(), "{target}: {entry}");
            assert!(source.is_char_boundary(start) && source.is_char_boundary(end));
            assert!(
                entry["source"]["path"]
                    .as_str()
                    .is_some_and(|path| path.starts_with("document")),
                "{target}: {entry}"
            );
            assert!(entry["type"].is_string(), "{target}: {entry}");
            assert!(entry["output"]["line"].is_u64(), "{target}: {entry}");
            assert!(entry["output"]["column"].is_u64(), "{target}: {entry}");
            assert!(entry["output"]["length"].is_u64(), "{target}: {entry}");
        }
        let span_text = |entry: &serde_json::Value| {
            let span = &entry["source"]["span"];
            let start = span["start"].as_u64().unwrap() as usize;
            let end = span["end"].as_u64().unwrap() as usize;
            source[start..end].to_string()
        };
        let heading = entries
            .iter()
            .find(|entry| entry["type"] == "heading")
            .expect("the heading is mapped");
        assert_eq!(span_text(heading), "~~ Scope", "{target}");
        let cell = entries
            .iter()
            .find(|entry| entry["type"] == "table-cell")
            .expect("the table cell is mapped");
        assert_eq!(span_text(cell), "Sample", "{target}");
        assert!(rendered.contains("Sample"), "{target}");

        // A second run produces byte-identical output and map.
        let again = document.directory.join(format!("again-{target}"));
        let second = run(&[
            "render",
            document.path.to_str().unwrap(),
            "--target",
            target,
            "--out",
            again.to_str().unwrap(),
            "--source-map",
        ]);
        assert_eq!(
            second.status.code(),
            Some(0),
            "{target}: {}",
            stderr(&second)
        );
        assert_eq!(
            fs::read_to_string(again.join(format!("render.{extension}.map.json"))).unwrap(),
            map_text,
            "{target}: the map is deterministic"
        );
        assert_eq!(
            fs::read_to_string(again.join(format!("render.{extension}"))).unwrap(),
            rendered,
            "{target}: the output is deterministic"
        );
    }
}

#[test]
fn render_source_map_requires_an_out_directory() {
    let document = TempDocument::new("render", "~~ Scope\n");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--source-map",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("--source-map requires --out"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn render_reports_the_loss_of_a_lossy_target() {
    let document = TempDocument::new(
        "render",
        "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n",
    );
    let output = run(&["render", document.path.to_str().unwrap(), "--target", "csv"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let errors = stderr(&output);
    assert!(
        errors.contains("loss: document: content has no csv column"),
        "{errors}"
    );
    assert!(
        errors.contains("loss: document.#scope: content has no csv column"),
        "{errors}"
    );
}

#[test]
fn render_html_theme_and_highlight_flags_embed_css_and_tokens() {
    let document = TempDocument::new(
        "themed",
        "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\n{\ntype: table\nheader-rows: 1\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: code\nsurface: ruby\n\ndef greet\n  puts \"<hi>\"\nend\n}\n",
    );
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--theme",
        "dark",
        "--highlight",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let html = stdout(&output);
    assert!(html.contains("<style>"), "{html}");
    assert!(html.contains("prefers-color-scheme: dark"), "{html}");
    assert!(html.contains(":root { color-scheme: dark;"), "{html}");
    assert!(html.contains("table { border-collapse: collapse"), "{html}");
    assert!(
        html.contains("<span class=\"tok-keyword\">def</span>"),
        "{html}"
    );
    assert!(html.contains("&lt;hi&gt;"), "{html}");
    assert!(!html.contains("<hi>"), "{html}");
}

#[test]
fn render_html_honours_the_document_theme_and_highlight_directive() {
    let document = TempDocument::new(
        "directive",
        "document {\n  output {\n    html { theme: light, highlight: true }\n  }\n}\n\n~~ Scope\n\n{\ntype: code\nsurface: python\n\nreturn 1\n}\n",
    );
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let html = stdout(&output);
    assert!(html.contains("<style>"), "{html}");
    assert!(html.contains(":root { color-scheme: light;"), "{html}");
    assert!(html.contains("tok-keyword"), "{html}");
}

#[test]
fn render_reports_an_unknown_theme() {
    let document = TempDocument::new("theme", "~~ Scope\n");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--theme",
        "solarized",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("unknown theme"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn render_resolves_numbering_xrefs_and_toc() {
    let document = TempDocument::new(
        "numbered",
        "document {\n  output {\n    numbering { sections: true, figures: true, tables: true }\n  }\n  toc: true\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nSee { xref(#clause-1) } and { xref(#tab-1) }.\n\n~~ Clause\ntype: iso-standard.section.clause\nid: clause-1\n\n{\ntype: table\nid: tab-1\nheader-rows: 1\ntitle: Values\n\n| A | B |\n| 1 | 2 |\n}\n",
    );
    let html_output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
    ]);
    assert_eq!(
        html_output.status.code(),
        Some(0),
        "{}",
        stderr(&html_output)
    );
    let html = stdout(&html_output);
    assert!(html.contains("<nav class=\"toc\""), "{html}");
    assert!(
        html.contains("<a href=\"#scope\" lang=\"en\">1 Scope</a>"),
        "{html}"
    );
    assert!(
        html.contains("<a href=\"#clause-1\" lang=\"en\">2 Clause</a>"),
        "{html}"
    );
    assert!(html.contains("<h1 lang=\"en\">2 Clause</h1>"), "{html}");
    assert!(
        html.contains("<a class=\"xref\" href=\"#clause-1\" lang=\"en\">Clause 2</a>"),
        "{html}"
    );
    assert!(
        html.contains("<a class=\"xref\" href=\"#tab-1\" lang=\"en\">Table 1</a>"),
        "{html}"
    );
    assert!(
        html.contains("<caption lang=\"en\">Table 1: Values</caption>"),
        "{html}"
    );

    let text_output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "text",
    ]);
    assert_eq!(
        text_output.status.code(),
        Some(0),
        "{}",
        stderr(&text_output)
    );
    let text = stdout(&text_output);
    assert!(
        text.starts_with("table of contents:\n  1 Scope\n  2 Clause\n"),
        "{text}"
    );
    assert!(text.contains("reference: Clause 2"), "{text}");
    assert!(text.contains("reference: Table 1"), "{text}");
}

fn lsp_frame(value: &serde_json::Value) -> String {
    let text = value.to_string();
    format!("Content-Length: {}\r\n\r\n{}", text.len(), text)
}

fn lsp_read(reader: &mut std::io::BufReader<std::process::ChildStdout>) -> serde_json::Value {
    use std::io::{BufRead, Read};
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("the server header reads");
        if line.trim().is_empty() {
            break;
        }
        if let Some(rest) = line.trim().strip_prefix("Content-Length:") {
            length = rest.trim().parse().expect("a content length");
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).expect("the server body reads");
    serde_json::from_slice(&body).expect("the server body is JSON")
}

fn lsp_send(stdin: &mut std::process::ChildStdin, value: &serde_json::Value) {
    use std::io::Write;
    stdin
        .write_all(lsp_frame(value).as_bytes())
        .expect("the message writes");
    stdin.flush().expect("the message flushes");
}

#[test]
fn lsp_answers_initialize_diagnostics_formatting_and_shutdown() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let response = lsp_read(&mut reader);
    assert_eq!(response["id"], 1);
    assert!(
        response["result"]["capabilities"]["documentFormattingProvider"].is_boolean(),
        "{response}"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": "file:///tmp/selagraph-lsp-test.sel", "languageId": "selagraph", "version": 1, "text": "{\ntype: note\n"}}
        }),
    );
    let diagnostics = lsp_read(&mut reader);
    assert_eq!(diagnostics["method"], "textDocument/publishDiagnostics");
    assert_eq!(
        diagnostics["params"]["diagnostics"][0]["code"],
        "SG-Lex-002"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {"textDocument": {"uri": "file:///tmp/selagraph-lsp-test.sel", "version": 2}, "contentChanges": [{"text": "~~ Scope\ntype:   iso-standard.section.scope\n"}]}
        }),
    );
    let clean = lsp_read(&mut reader);
    assert_eq!(clean["method"], "textDocument/publishDiagnostics");
    assert!(
        clean["params"]["diagnostics"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "{clean}"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/formatting",
            "params": {"textDocument": {"uri": "file:///tmp/selagraph-lsp-test.sel"}}
        }),
    );
    let formatted = lsp_read(&mut reader);
    assert_eq!(formatted["id"], 2);
    assert!(formatted["result"].is_array(), "{formatted}");

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null}),
    );
    let shutdown = lsp_read(&mut reader);
    assert_eq!(shutdown["id"], 3);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn test_runs_the_conformance_suite() {
    let suite = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite");
    if !suite.is_dir() {
        return;
    }
    let output = run(&["test", "--conformance", suite.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("0 failed"), "{}", stdout(&output));
    assert!(
        stdout(&output).contains("class: engine"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn test_runs_the_conformance_suite_by_class() {
    let suite = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite");
    if !suite.is_dir() {
        return;
    }
    let directory = suite.to_str().unwrap();
    for (class, cases) in [
        ("reader", 25),
        ("evaluator", 54),
        ("validator", 131),
        ("projector", 197),
        ("engine", 686),
    ] {
        let output = run(&["test", "--conformance", directory, "--class", class]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{class}: {}",
            stderr(&output)
        );
        let text = stdout(&output);
        assert!(text.contains(&format!("class: {class}")), "{class}: {text}");
        assert!(
            text.contains(&format!("0 failed, {cases} passed")),
            "{class}: {text}"
        );
    }
    let conformance = format!("--conformance={directory}");
    let equals = run(&["test", &conformance, "--class=evaluator"]);
    assert_eq!(equals.status.code(), Some(0), "{}", stderr(&equals));
    assert!(
        stdout(&equals).contains("0 failed, 54 passed"),
        "{}",
        stdout(&equals)
    );
    let unknown = run(&["test", "--conformance", directory, "--class", "nope"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(
        stderr(&unknown).contains("unknown conformance class `nope`"),
        "{}",
        stderr(&unknown)
    );
    let missing = run(&["test", "--conformance", directory, "--class"]);
    assert_eq!(missing.status.code(), Some(2));
}

#[test]
fn lsp_serves_hover_definition_completion_symbols_rename_and_code_actions() {
    use std::process::Stdio;
    let document = TempDocument::new(
        "lsp-features",
        "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\n\nThe mass is #scope.\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(
        document.directory.join("models/m.lml"),
        "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n    attribute moisture, String\n  }\n}\n",
    )
    .expect("the model writes");
    let uri = format!("file://{}", document.path.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let capabilities = lsp_read(&mut reader);
    for capability in [
        "hoverProvider",
        "definitionProvider",
        "documentSymbolProvider",
        "renameProvider",
        "codeActionProvider",
        "documentRangeFormattingProvider",
    ] {
        assert_eq!(
            capabilities["result"]["capabilities"][capability],
            serde_json::json!(true),
            "{capabilities}"
        );
    }
    assert!(
        capabilities["result"]["capabilities"]["completionProvider"]["triggerCharacters"]
            .is_array(),
        "{capabilities}"
    );

    let source = fs::read_to_string(&document.path).expect("the document reads");
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "languageId": "selagraph", "version": 1, "text": source}}
        }),
    );
    let opened = lsp_read(&mut reader);
    assert_eq!(opened["method"], "textDocument/publishDiagnostics");
    assert!(
        opened["params"]["diagnostics"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "{opened}"
    );

    let request = |id: u64, method: &str, params: serde_json::Value| serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});

    // Hover: the type declaration names the class, the model and its slots.
    lsp_send(
        &mut stdin,
        &request(
            2,
            "textDocument/hover",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 8}}),
        ),
    );
    let hovered_type = lsp_read(&mut reader);
    let text = hovered_type["result"]["contents"]["value"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("m.sample"), "{hovered_type}");
    assert!(text.contains("Sample"), "{hovered_type}");
    assert!(text.contains("mass"), "{hovered_type}");
    assert!(text.contains("String"), "{hovered_type}");

    // Hover: a slot line names the slot, its class and its type.
    lsp_send(
        &mut stdin,
        &request(
            3,
            "textDocument/hover",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 6, "character": 1}}),
        ),
    );
    let hovered_slot = lsp_read(&mut reader);
    let text = hovered_slot["result"]["contents"]["value"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("mass"), "{hovered_slot}");
    assert!(text.contains("m.sample"), "{hovered_slot}");
    assert!(text.contains("String"), "{hovered_slot}");
    assert!(text.contains("required"), "{hovered_slot}");

    // Definition: a type value follows to the class in the model file.
    lsp_send(
        &mut stdin,
        &request(
            4,
            "textDocument/definition",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 8}}),
        ),
    );
    let defined_type = lsp_read(&mut reader);
    assert!(
        defined_type["result"]["uri"]
            .as_str()
            .unwrap_or("")
            .ends_with("models/m.lml"),
        "{defined_type}"
    );
    assert_eq!(
        defined_type["result"]["range"]["start"]["line"], 3,
        "{defined_type}"
    );

    // Definition: a `#id` reference follows to its `id:` declaration.
    lsp_send(
        &mut stdin,
        &request(
            5,
            "textDocument/definition",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 8, "character": 15}}),
        ),
    );
    let defined_id = lsp_read(&mut reader);
    assert_eq!(
        defined_id["result"]["uri"],
        serde_json::json!(uri),
        "{defined_id}"
    );
    assert_eq!(
        defined_id["result"]["range"]["start"]["line"], 4,
        "{defined_id}"
    );

    // Completion after `type:` offers the type values of the loaded model.
    lsp_send(
        &mut stdin,
        &request(
            6,
            "textDocument/completion",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 8}}),
        ),
    );
    let types = lsp_read(&mut reader);
    let labels: Vec<&str> = types["result"]
        .as_array()
        .expect("completion is an array")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert_eq!(labels, vec!["m.sample"], "{types}");

    // Completion in a declaration position offers the slots of the type and
    // the structural keys.
    lsp_send(
        &mut stdin,
        &request(
            7,
            "textDocument/completion",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 6, "character": 0}}),
        ),
    );
    let slots = lsp_read(&mut reader);
    let labels: Vec<&str> = slots["result"]
        .as_array()
        .expect("completion is an array")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    for label in ["mass", "moisture", "type", "id"] {
        assert!(labels.contains(&label), "{label} missing from {slots}");
    }

    // Document symbols: the sections of the document, with their type.
    lsp_send(
        &mut stdin,
        &request(
            8,
            "textDocument/documentSymbol",
            serde_json::json!({"textDocument": {"uri": uri}}),
        ),
    );
    let symbols = lsp_read(&mut reader);
    let symbols = symbols["result"].as_array().expect("symbols are an array");
    assert_eq!(symbols.len(), 1, "{symbols:?}");
    assert_eq!(symbols[0]["name"], "Scope");
    assert_eq!(symbols[0]["detail"], "m.sample");
    assert_eq!(symbols[0]["range"]["start"]["line"], 2);
    assert_eq!(symbols[0]["selectionRange"]["start"]["line"], 2);

    // Range formatting answers with the canonical form of the engine.
    lsp_send(
        &mut stdin,
        &request(
            9,
            "textDocument/rangeFormatting",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 8, "character": 19}}
            }),
        ),
    );
    let range_formatting = lsp_read(&mut reader);
    assert!(
        range_formatting["result"]
            .as_array()
            .is_some_and(|edits| !edits.is_empty()),
        "{range_formatting}"
    );

    // Rename: the identifier and every reference to it.
    lsp_send(
        &mut stdin,
        &request(
            10,
            "textDocument/rename",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "position": {"line": 4, "character": 5},
                "newName": "clause-1"
            }),
        ),
    );
    let renamed = lsp_read(&mut reader);
    let edits = renamed["result"]["changes"][&uri]
        .as_array()
        .unwrap_or_else(|| panic!("the edits of the document: {renamed}"));
    assert_eq!(edits.len(), 2, "{renamed}");
    assert_eq!(
        edits[0]["range"]["start"],
        serde_json::json!({"line": 4, "character": 4})
    );
    assert_eq!(
        edits[0]["range"]["end"],
        serde_json::json!({"line": 4, "character": 9})
    );
    assert_eq!(
        edits[1]["range"]["start"],
        serde_json::json!({"line": 8, "character": 13})
    );
    assert_eq!(
        edits[1]["range"]["end"],
        serde_json::json!({"line": 8, "character": 18})
    );
    assert!(
        edits.iter().all(|edit| edit["newText"] == "clause-1"),
        "{renamed}"
    );

    // Code actions: the canonical form is offered as a source action.
    lsp_send(
        &mut stdin,
        &request(
            11,
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                "context": {"diagnostics": []}
            }),
        ),
    );
    let source_actions = lsp_read(&mut reader);
    assert!(
        source_actions["result"]
            .as_array()
            .is_some_and(|actions| actions
                .iter()
                .any(|action| action["kind"] == "source.fixAll")),
        "{source_actions}"
    );

    // Code actions: the heading depth diagnostic gets a quick fix.
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": uri, "version": 2},
                "contentChanges": [{"text": "~~~~~~~ Bad\n\nBody.\n"}]
            }
        }),
    );
    let published = lsp_read(&mut reader);
    let diagnostics = published["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics are an array");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "SG-Lex-008"),
        "{published}"
    );
    lsp_send(
        &mut stdin,
        &request(
            12,
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 7}},
                "context": {"diagnostics": diagnostics}
            }),
        ),
    );
    let actions = lsp_read(&mut reader);
    let actions = actions["result"].as_array().expect("actions are an array");
    let quick_fix = actions
        .iter()
        .find(|action| action["kind"] == "quickfix")
        .unwrap_or_else(|| panic!("a quick fix: {actions:?}"));
    assert_eq!(quick_fix["edit"]["changes"][&uri][0]["newText"], "~~~~~~");
    assert_eq!(
        quick_fix["edit"]["changes"][&uri][0]["range"]["start"],
        serde_json::json!({"line": 0, "character": 0})
    );
    assert_eq!(
        quick_fix["edit"]["changes"][&uri][0]["range"]["end"],
        serde_json::json!({"line": 0, "character": 7})
    );
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 13, "method": "shutdown", "params": null}),
    );
    let shutdown = lsp_read(&mut reader);
    assert_eq!(shutdown["id"], 13);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn matrix_prints_the_projection_matrix_of_the_loaded_models() {
    let document = TempDocument::new(
        "matrix",
        "use m from \"models/m.selm\"\n\n~~ Scope\n\ntype: m.sample\nmass: 2.5 µg\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(
        document.directory.join("models/m.selm"),
        "lml \"1.0\"\n\nprofile m {\n  projection card { target: \"html\" }\n  projection data { target: \"json\" }\n}\n\nmodels M {\n  class Sample {\n    attribute mass, String\n  }\n}\n",
    )
    .expect("the model writes");
    let output = run(&["matrix", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("the matrix is JSON");
    assert_eq!(
        value,
        serde_json::json!([
            {"type": "m.sample", "model": "m", "projection": "card", "target": "html", "served": true},
            {"type": "m.sample", "model": "m", "projection": "data", "target": "json", "served": true}
        ])
    );
}

#[test]
fn matrix_rows_carry_the_model_documentation() {
    let document = TempDocument::new(
        "matrix-doc",
        "use m from \"models/m.selm\"\n\n~~ Scope\n\ntype: m.sample\nmass: 2.5 µg\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(
        document.directory.join("models/m.selm"),
        "lml \"1.0\"\n\nprofile m {\n  projection card { target: \"html\" }\n}\n\nmodels M {\n  /// A sample of rice.\n  class Sample {\n    /// The mass of the sample.\n    attribute mass, String\n  }\n}\n",
    )
    .expect("the model writes");
    let output = run(&["matrix", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("the matrix is JSON");
    assert_eq!(
        value,
        serde_json::json!([
            {
                "type": "m.sample",
                "model": "m",
                "projection": "card",
                "target": "html",
                "served": true,
                "description": "A sample of rice."
            }
        ])
    );
}

#[test]
fn lsp_hover_shows_model_documentation_comments() {
    use std::process::Stdio;
    let document = TempDocument::new(
        "lsp-hover-doc",
        "use m from \"models/m.selm\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\nmoisture: 0.1\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(
        document.directory.join("models/m.selm"),
        "lml \"1.0\"\n\nmodels M {\n  /// A sample of rice.\n  class Sample {\n    /// The mass of the sample.\n    attribute mass, String { cardinality 1 }\n    /// A retired slot.\n    @deprecated: \"1.1\", replacement: mass\n    attribute moisture, String\n  }\n}\n",
    )
    .expect("the model writes");
    let uri = format!("file://{}", document.path.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let _ = lsp_read(&mut reader);
    let source = fs::read_to_string(&document.path).expect("the document reads");
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "languageId": "selagraph", "version": 1, "text": source}}
        }),
    );
    let opened = lsp_read(&mut reader);
    assert_eq!(opened["method"], "textDocument/publishDiagnostics");

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 3, "character": 8}}
        }),
    );
    let hovered_type = lsp_read(&mut reader);
    let text = hovered_type["result"]["contents"]["value"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("A sample of rice."), "{hovered_type}");

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 6, "character": 1}}
        }),
    );
    let hovered_slot = lsp_read(&mut reader);
    let text = hovered_slot["result"]["contents"]["value"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("The mass of the sample."), "{hovered_slot}");

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": uri}, "position": {"line": 7, "character": 1}}
        }),
    );
    let hovered_deprecated = lsp_read(&mut reader);
    let text = hovered_deprecated["result"]["contents"]["value"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("A retired slot."), "{hovered_deprecated}");
    assert!(
        text.contains("Deprecated since version 1.1 — use `mass`."),
        "{hovered_deprecated}"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 5, "method": "shutdown", "params": null}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    let _ = child.wait();
}

#[test]
fn matrix_of_a_document_without_model_declarations_is_empty() {
    let document = TempDocument::new("matrix-empty", "~~ Scope\n\nBody.\n");
    let output = run(&["matrix", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "[]");
}

#[test]
fn round_trip_reports_a_lossless_document() {
    let document = TempDocument::new(
        "round-trip",
        "~~ Scope\ntype:   iso-standard.section.scope\n\nBody.\n",
    );
    let output = run(&["round-trip", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "lossless");
}

#[test]
fn round_trip_reports_the_diagnostics_of_a_broken_document() {
    let document = TempDocument::new("round-trip-broken", "{\ntype: note\n");
    let output = run(&["round-trip", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("SG-Lex-002"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn check_reports_a_static_type_error_without_evaluating() {
    let document = TempDocument::new(
        "static",
        "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\" + 1\n",
    );
    let output = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(text.contains("SG-Type-001"), "{text}");
    assert!(
        !text.contains("SG-Eval-005"),
        "the static check reports without evaluating: {text}"
    );
}

#[test]
fn lsp_publishes_static_check_diagnostics() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///tmp/selagraph-lsp-static.sel",
                    "languageId": "selagraph",
                    "version": 1,
                    "text": "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\" + 1\n"
                }
            }
        }),
    );
    let published = lsp_read(&mut reader);
    assert_eq!(published["method"], "textDocument/publishDiagnostics");
    let diagnostics = published["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics are an array");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "SG-Type-001"
                && diagnostic["source"] == "selagraph"),
        "{published}"
    );
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn lock_writes_a_deterministic_lockfile_and_verifies_the_model() {
    let document = TempDocument::new(
        "lock",
        "use m@1.2.0 from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nmass: 2.5 µg\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    let model_path = document.directory.join("models/m.lml");
    let model = "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n";
    fs::write(&model_path, model).expect("the model writes");

    let output = run(&["lock", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let lock_path = document.directory.join("selagraph.lock");
    assert_eq!(stdout(&output).trim(), lock_path.display().to_string());
    let lock_text = fs::read_to_string(&lock_path).expect("the lockfile is written");
    assert!(lock_text.contains("version: 1.2.0"), "{lock_text}");
    assert!(lock_text.contains("location: models/m.lml"), "{lock_text}");
    let checksum = selagraph::registry::checksum_of(model.as_bytes());
    assert!(
        lock_text.contains(&format!("checksum: {checksum}")),
        "{lock_text}"
    );

    let first = fs::read(&lock_path).expect("the lockfile reads");
    let again = run(&["lock", document.path.to_str().unwrap()]);
    assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
    assert_eq!(
        fs::read(&lock_path).unwrap(),
        first,
        "the same inputs produce the same lockfile bytes"
    );

    let checked = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));

    fs::write(&model_path, format!("{model}// tampered\n")).expect("the model is tampered");
    let broken = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(broken.status.code(), Some(1));
    assert!(
        stdout(&broken).contains("SG-Model-002"),
        "{}",
        stdout(&broken)
    );
    let broken_lock = run(&["lock", document.path.to_str().unwrap()]);
    assert_eq!(broken_lock.status.code(), Some(1));
    assert!(
        stderr(&broken_lock).contains("SG-Model-002"),
        "{}",
        stderr(&broken_lock)
    );
    assert_eq!(
        fs::read(&lock_path).unwrap(),
        first,
        "a failed lock leaves the lockfile unchanged"
    );
}

// --- authoring verbs: repl, explain, mcp, new, completions, formats ---------

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "selagraph-cli-test-{}-dir-{name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("the temporary directory creates");
        TempDir { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_with_stdin(args: &[&str], input: &str) -> Output {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the selagraph binary starts");
    {
        let mut stdin = child.stdin.take().expect("the child stdin");
        stdin.write_all(input.as_bytes()).expect("the input writes");
    }
    child.wait_with_output().expect("the binary finishes")
}

fn mcp_send(stdin: &mut std::process::ChildStdin, value: &serde_json::Value) {
    use std::io::Write;
    stdin
        .write_all(value.to_string().as_bytes())
        .expect("the message writes");
    stdin.write_all(b"\n").expect("the newline writes");
    stdin.flush().expect("the message flushes");
}

fn mcp_read(reader: &mut std::io::BufReader<std::process::ChildStdout>) -> serde_json::Value {
    use std::io::BufRead;
    let mut line = String::new();
    let read = reader.read_line(&mut line).expect("the response reads");
    assert!(read > 0, "the server closed its stdout");
    serde_json::from_str(line.trim()).unwrap_or_else(|_| panic!("the response is JSON: {line}"))
}

fn mcp_tool_text(response: &serde_json::Value) -> serde_json::Value {
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("a text content block: {response}"));
    serde_json::from_str(text).unwrap_or_else(|_| panic!("the content text is JSON: {text}"))
}

fn wait_until<F: FnMut() -> bool>(mut predicate: F) {
    let start = std::time::Instant::now();
    while !predicate() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "the condition holds in time"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn repl_evaluates_expressions_and_commands_and_survives_errors() {
    let first = TempDocument::new(
        "repl-doc",
        "use rice\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\n{\ntype: rice.sample\nid: s1\nmass: 2.5 µg\n}\n",
    );
    let second = TempDocument::new(
        "repl-other",
        "~~ One\ntype: iso-standard.section.scope\n\n~~ Two\ntype: iso-standard.section.scope\n",
    );
    let input = format!(
        "count(sections)\n.type rice.sample\n.load {}\ncount(sections)\nsections.nope\n.help\n.quit\n",
        second.path.display()
    );
    let output = run_with_stdin(&["repl", first.path.to_str().unwrap()], &input);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.lines().any(|line| line.trim() == "1"), "{text}");
    assert!(text.contains("\"rice.sample\""), "{text}");
    assert!(text.contains("loaded "), "{text}");
    assert!(text.lines().any(|line| line.trim() == "2"), "{text}");
    assert!(text.contains(".type"), "the help prints: {text}");
    let errors = stderr(&output);
    assert!(errors.contains("SG-"), "{errors}");
    assert!(
        errors.contains("resolves to no slot"),
        "the diagnostic message prints: {errors}"
    );
}

#[test]
fn repl_handles_multiline_input_and_exits_zero_on_end_of_input() {
    let document = TempDocument::new(
        "repl-multiline",
        "~~ One\ntype: iso-standard.section.scope\n\n~~ Two\ntype: iso-standard.section.scope\n",
    );
    let output = run_with_stdin(
        &["repl", document.path.to_str().unwrap()],
        "count(\nsections\n)\n1 + \\\n2\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.lines().any(|line| line.trim() == "2"), "{text}");
    assert!(text.lines().any(|line| line.trim() == "3"), "{text}");

    let broken = TempDocument::new("repl-empty", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run_with_stdin(
        &["repl", broken.path.to_str().unwrap()],
        "sections.nope\ncount(sections)\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stderr(&output).contains("SG-"), "{}", stderr(&output));
    assert!(
        stdout(&output).lines().any(|line| line.trim() == "1"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn explain_traces_rules_expressions_slots_and_failing_steps() {
    let document = TempDocument::new(
        "explain-rule",
        "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nrule copy {\n  for s in sections {\n    {\n    type: outline.entry\n    title: { s.title }\n    }\n  }\n}\n",
    );
    let path = document.path.to_str().unwrap();

    let document_trace = run(&["explain", path]);
    assert_eq!(
        document_trace.status.code(),
        Some(0),
        "{}",
        stderr(&document_trace)
    );
    let text = stdout(&document_trace);
    assert!(text.contains("steps:"), "{text}");
    assert!(text.contains("rule copy"), "{text}");
    assert!(text.contains("outline.entry"), "{text}");
    assert!(text.contains("result:"), "{text}");

    let expression = run(&["explain", path, "--expr", "count(sections)"]);
    assert_eq!(expression.status.code(), Some(0), "{}", stderr(&expression));
    let text = stdout(&expression);
    assert!(text.contains("expression: count(sections)"), "{text}");
    assert!(text.contains("expression sections =>"), "{text}");
    assert!(text.contains("expression count(sections) => 1"), "{text}");
    assert!(text.contains("result: 1"), "{text}");

    let failing = run(&["explain", path, "--expr", "sections.nope"]);
    assert_eq!(failing.status.code(), Some(1));
    let text = stdout(&failing);
    assert!(text.contains("sections.nope ! SG-Unresolved-002"), "{text}");
    assert!(
        stderr(&failing).contains("SG-Unresolved-002"),
        "{}",
        stderr(&failing)
    );

    let slot = run(&["explain", path, "--slot", "document.#scope.title"]);
    assert_eq!(slot.status.code(), Some(0), "{}", stderr(&slot));
    let text = stdout(&slot);
    assert!(text.contains("slot: document.#scope.title"), "{text}");
    assert!(text.contains("result: Scope"), "{text}");

    let template_document = TempDocument::new(
        "explain-template",
        "template note(text: string) -> iso-standard.note {\n  text: text\n}\n",
    );
    let template = run(&[
        "explain",
        template_document.path.to_str().unwrap(),
        "--expr=note(\"hi\")",
    ]);
    assert_eq!(template.status.code(), Some(0), "{}", stderr(&template));
    let text = stdout(&template);
    assert!(text.contains("template note"), "{text}");
    assert!(text.contains("result:"), "{text}");
}

#[test]
fn mcp_initializes_lists_tools_and_calls_them() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the MCP server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2024-11-05"}
        }),
    );
    let initialized = mcp_read(&mut reader);
    assert_eq!(initialized["id"], 1, "{initialized}");
    assert_eq!(initialized["result"]["serverInfo"]["name"], "selagraph");
    assert_eq!(initialized["result"]["protocolVersion"], "2024-11-05");
    assert!(initialized["result"]["capabilities"]["tools"].is_object());

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );
    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
    );
    let ping = mcp_read(&mut reader);
    assert_eq!(ping["id"], 2, "the notification answered nothing: {ping}");
    assert_eq!(ping["result"], serde_json::json!({}));

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}),
    );
    let listed = mcp_read(&mut reader);
    let tools = listed["result"]["tools"]
        .as_array()
        .expect("the tools are an array");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for name in [
        "selagraph_parse",
        "selagraph_check",
        "selagraph_evaluate",
        "selagraph_project",
        "selagraph_describe",
        "selagraph_matrix",
        "selagraph_round_trip",
        "selagraph_test",
    ] {
        assert!(names.contains(&name), "{name} missing from {names:?}");
    }
    assert!(tools
        .iter()
        .all(|tool| tool["inputSchema"]["type"] == "object"));

    let call = |stdin: &mut std::process::ChildStdin,
                id: u64,
                name: &str,
                arguments: serde_json::Value| {
        mcp_send(
            stdin,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": {"name": name, "arguments": arguments}
            }),
        );
    };

    call(
        &mut stdin,
        4,
        "selagraph_parse",
        serde_json::json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n"}),
    );
    let parsed = mcp_tool_text(&mcp_read(&mut reader));
    assert_eq!(parsed["ok"], true, "{parsed}");
    assert_eq!(parsed["graph"]["type"], "document", "{parsed}");

    call(
        &mut stdin,
        5,
        "selagraph_project",
        serde_json::json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n", "target": "json"}),
    );
    let projected = mcp_tool_text(&mcp_read(&mut reader));
    assert_eq!(projected["ok"], true, "{projected}");
    assert_eq!(projected["target"], "json");
    assert_eq!(projected["encoding"], "utf-8");
    assert!(projected["output"]
        .as_str()
        .is_some_and(|text| text.contains("iso-standard.section.scope")));

    call(
        &mut stdin,
        6,
        "selagraph_describe",
        serde_json::json!({"type": "rice.sample"}),
    );
    let described = mcp_tool_text(&mcp_read(&mut reader));
    assert_eq!(described["ok"], true, "{described}");
    assert_eq!(described["type"], "rice.sample");
    assert_eq!(described["describe"]["type"], "rice.sample", "{described}");
    assert_eq!(described["schema"]["title"], "rice.sample", "{described}");

    call(
        &mut stdin,
        7,
        "selagraph_check",
        serde_json::json!({"text": "{\ntype: note\n"}),
    );
    let checked = mcp_tool_text(&mcp_read(&mut reader));
    assert_eq!(checked["ok"], false, "{checked}");
    assert_eq!(checked["diagnostics"][0]["code"], "SG-Lex-002", "{checked}");
    assert_eq!(checked["diagnostics"][0]["span"]["line"], 1, "{checked}");

    call(
        &mut stdin,
        8,
        "selagraph_matrix",
        serde_json::json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n"}),
    );
    let matrix = mcp_tool_text(&mcp_read(&mut reader));
    assert_eq!(matrix["ok"], true, "{matrix}");
    assert_eq!(matrix["matrix"], serde_json::json!([]));

    call(
        &mut stdin,
        9,
        "selagraph_round_trip",
        serde_json::json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n"}),
    );
    let round_trip = mcp_tool_text(&mcp_read(&mut reader));
    assert_eq!(round_trip["ok"], true, "{round_trip}");
    assert_eq!(round_trip["lossless"], true, "{round_trip}");

    call(
        &mut stdin,
        13,
        "selagraph_evaluate",
        serde_json::json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n"}),
    );
    let evaluated = mcp_tool_text(&mcp_read(&mut reader));
    assert_eq!(evaluated["ok"], true, "{evaluated}");
    assert_eq!(evaluated["graph"]["type"], "document", "{evaluated}");

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 10, "method": "nope"}),
    );
    let unknown_method = mcp_read(&mut reader);
    assert_eq!(unknown_method["error"]["code"], -32601, "{unknown_method}");

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {"name": "selagraph_nope", "arguments": {}}
        }),
    );
    let unknown_tool = mcp_read(&mut reader);
    assert_eq!(unknown_tool["error"]["code"], -32602, "{unknown_tool}");

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 12, "method": "shutdown"}),
    );
    let shutdown = mcp_read(&mut reader);
    assert_eq!(shutdown["id"], 12, "{shutdown}");
    assert!(shutdown["result"].is_null(), "{shutdown}");

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    );
    drop(stdin);
    let status = child.wait().expect("the MCP server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn mcp_runs_the_conformance_suite_tool() {
    use std::process::Stdio;
    let suite = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite");
    if !suite.is_dir() {
        return;
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the MCP server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "selagraph_test",
                "arguments": {"dir": suite.to_str().unwrap()}
            }
        }),
    );
    let response = mcp_read(&mut reader);
    let report = mcp_tool_text(&response);
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["failed"], 0, "{report}");
    assert!(
        report["passed"].as_u64().is_some_and(|passed| passed > 0),
        "{report}"
    );
    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    );
    drop(stdin);
    let status = child.wait().expect("the MCP server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn mcp_upgrades_protocol_tools_resources_prompts_and_roots() {
    use std::process::Stdio;
    let inside = TempDocument::new("mcp-inside", "~~ Scope\ntype: iso-standard.section.scope\n");
    let outside = TempDocument::new(
        "mcp-outside",
        "~~ Scope\ntype: iso-standard.section.scope\n",
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args(["mcp", "--root", inside.directory.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the MCP server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2025-06-18"}
        }),
    );
    let initialized = mcp_read(&mut reader);
    assert_eq!(initialized["result"]["protocolVersion"], "2025-06-18");
    assert!(initialized["result"]["capabilities"]["resources"].is_object());
    assert!(initialized["result"]["capabilities"]["prompts"].is_object());
    assert!(initialized["result"]["instructions"]
        .as_str()
        .is_some_and(|text| text.contains("selagraph_check")));

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {"protocolVersion": "1999-01-01"}
        }),
    );
    let unsupported = mcp_read(&mut reader);
    assert_eq!(
        unsupported["result"]["protocolVersion"], "2025-11-25",
        "an arbitrary version is not echoed"
    );

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}),
    );
    let listed = mcp_read(&mut reader);
    let tools = listed["result"]["tools"].as_array().expect("tools");
    for name in [
        "selagraph_fmt",
        "selagraph_diff",
        "selagraph_merge",
        "selagraph_review",
        "selagraph_materialize",
        "selagraph_render",
        "selagraph_convert",
        "selagraph_lock",
        "selagraph_protect",
        "selagraph_verify_chain",
        "selagraph_types",
    ] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} missing"));
        assert_eq!(tool["outputSchema"]["type"], "object", "{name}");
        assert!(tool["annotations"]["readOnlyHint"].is_boolean(), "{name}");
        assert_eq!(tool["annotations"]["destructiveHint"], false, "{name}");
    }

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "selagraph_parse",
                "arguments": {"file": inside.path.to_str().unwrap()}
            }
        }),
    );
    let parsed = mcp_read(&mut reader);
    let text = parsed["result"]["content"][0]["text"]
        .as_str()
        .expect("text content");
    let parsed_text: serde_json::Value = serde_json::from_str(text).expect("JSON text");
    assert_eq!(parsed["result"]["structuredContent"], parsed_text);
    assert_eq!(parsed["result"]["structuredContent"]["ok"], true);

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "selagraph_parse",
                "arguments": {"file": outside.path.to_str().unwrap()}
            }
        }),
    );
    let denied = mcp_read(&mut reader);
    assert_eq!(denied["result"]["isError"], true, "{denied}");
    assert_eq!(denied["result"]["structuredContent"]["ok"], false);
    assert!(denied["result"]["structuredContent"]["error"]
        .as_str()
        .is_some_and(|message| message.contains("outside the allowed roots")));

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 6, "method": "resources/list", "params": {}}),
    );
    let resources = mcp_read(&mut reader);
    assert!(resources["result"]["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .any(|resource| resource["uri"] == "selagraph://docs/index"));

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "resources/read",
            "params": {"uri": "selagraph://docs/core-1"}
        }),
    );
    let doc = mcp_read(&mut reader);
    assert!(doc["result"]["contents"][0]["text"]
        .as_str()
        .is_some_and(|text| text.contains("Core I")));

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 8, "method": "prompts/list", "params": {}}),
    );
    let prompts = mcp_read(&mut reader);
    assert!(prompts["result"]["prompts"]
        .as_array()
        .expect("prompts")
        .iter()
        .any(|prompt| prompt["name"] == "validate"));

    mcp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "prompts/get",
            "params": {"name": "validate", "arguments": {"file": "doc.sel"}}
        }),
    );
    let prompt = mcp_read(&mut reader);
    assert!(prompt["result"]["messages"][0]["content"]["text"]
        .as_str()
        .is_some_and(|text| text.contains("doc.sel")));

    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    );
    drop(stdin);
    let status = child.wait().expect("the MCP server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn new_scaffolds_a_clean_project_and_refuses_to_overwrite() {
    let directory = TempDir::new("new-project");
    let project = directory.path.join("project");
    let output = run(&["new", project.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let document = project.join("document.sel");
    let lock = project.join("selagraph.lock");
    assert!(document.is_file(), "document.sel is created");
    assert!(lock.is_file(), "selagraph.lock is created");
    assert!(
        stdout(&output).contains("document.sel"),
        "{}",
        stdout(&output)
    );
    let checked = run(&["check", document.to_str().unwrap()]);
    assert_eq!(checked.status.code(), Some(0), "{}", stdout(&checked));
    let formatted = run(&["fmt", "--check", document.to_str().unwrap()]);
    assert_eq!(formatted.status.code(), Some(0), "{}", stdout(&formatted));

    let original = fs::read_to_string(&document).expect("the starter reads");
    let again = run(&["new", project.to_str().unwrap()]);
    assert_eq!(again.status.code(), Some(1));
    assert!(
        stderr(&again).contains("refusing to overwrite"),
        "{}",
        stderr(&again)
    );
    assert_eq!(
        fs::read_to_string(&document).expect("the starter still reads"),
        original
    );

    let model_project = directory.path.join("model-project");
    let modelled = run(&["new", model_project.to_str().unwrap(), "--model"]);
    assert_eq!(modelled.status.code(), Some(0), "{}", stderr(&modelled));
    assert!(model_project.join("models/sample.lml").is_file());
    let lock_text =
        fs::read_to_string(model_project.join("selagraph.lock")).expect("the model lockfile reads");
    assert!(lock_text.contains("sample:"), "{lock_text}");
    let document = model_project.join("document.sel");
    let checked = run(&["check", document.to_str().unwrap()]);
    assert_eq!(checked.status.code(), Some(0), "{}", stdout(&checked));
    let formatted = run(&["fmt", "--check", document.to_str().unwrap()]);
    assert_eq!(formatted.status.code(), Some(0), "{}", stdout(&formatted));
}

#[test]
fn fmt_diff_prints_a_unified_diff_and_check_sets_the_exit_code() {
    let messy = TempDocument::new("fmt-diff", "~~   Scope\ntype:iso-standard.section.scope\n");
    let path = messy.path.to_str().unwrap();
    let output = run(&["fmt", "--diff", path]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.starts_with("--- "), "{text}");
    assert!(text.contains("\n+++ "), "{text}");
    assert!(text.contains("@@ -1,2 +1,2 @@"), "{text}");
    assert!(text.contains("-~~   Scope"), "{text}");
    assert!(text.contains("+~~ Scope"), "{text}");
    assert!(text.contains("+type: iso-standard.section.scope"), "{text}");
    assert!(!text.contains("not formatted"), "{text}");

    let checked = run(&["fmt", "--diff", "--check", path]);
    assert_eq!(checked.status.code(), Some(1));
    assert_eq!(stdout(&checked), text);

    let formatted = TempDocument::new(
        "fmt-diff-clean",
        "~~ Scope\ntype: iso-standard.section.scope\n",
    );
    let clean = run(&["fmt", "--diff", "--check", formatted.path.to_str().unwrap()]);
    assert_eq!(clean.status.code(), Some(0), "{}", stderr(&clean));
    assert!(stdout(&clean).is_empty(), "{}", stdout(&clean));
}

#[test]
fn check_format_json_and_sarif_print_machine_readable_diagnostics() {
    let broken = TempDocument::new("check-json", "{\ntype: note\n");
    let path = broken.path.to_str().unwrap();
    let json = run(&["check", "--format", "json", path]);
    assert_eq!(json.status.code(), Some(1));
    let text = stdout(&json);
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines.len(), 1, "{text}");
    let object: serde_json::Value =
        serde_json::from_str(lines[0]).expect("the diagnostic line is JSON");
    for key in ["file", "code", "path", "slot", "value", "message", "span"] {
        assert!(object.get(key).is_some(), "{key} missing from {object}");
    }
    assert_eq!(object["file"], path);
    assert_eq!(object["code"], "SG-Lex-002");
    assert_eq!(object["span"]["line"], 1, "{object}");

    let clean = TempDocument::new(
        "check-json-clean",
        "~~ Scope\ntype: iso-standard.section.scope\n",
    );
    let output = run(&["check", "--format=json", clean.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));

    let sarif = run(&["check", "--format", "sarif", path]);
    assert_eq!(sarif.status.code(), Some(1));
    let document: serde_json::Value =
        serde_json::from_str(&stdout(&sarif)).expect("the SARIF output is JSON");
    assert_eq!(document["version"], "2.1.0");
    assert_eq!(document["runs"][0]["tool"]["driver"]["name"], "selagraph");
    assert_eq!(document["runs"][0]["results"][0]["ruleId"], "SG-Lex-002");
    assert_eq!(
        document["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["region"]
            ["startLine"],
        1
    );

    let invalid = run(&["check", "--format", "nope", path]);
    assert_eq!(invalid.status.code(), Some(2));
}

#[test]
fn check_watch_rechecks_when_a_document_changes() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let document = TempDocument::new("check-watch", "{\ntype: note\n");
    let path = document.path.clone();
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args(["check", "--watch", path.to_str().unwrap()])
        .env("SELAGRAPH_WATCH_INTERVAL_MS", "50")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the watching checker starts");
    let stdout = child.stdout.take().expect("the checker stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("the first check prints");
    assert!(line.contains("SG-Lex-002"), "{line}");
    // Drain the source line and caret underline of the first diagnostic.
    for _ in 0..3 {
        let mut rest = String::new();
        reader.read_line(&mut rest).expect("the snippet prints");
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(
        &path,
        "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\" + 1\n",
    )
    .expect("the document changes");
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("the re-check prints after the change");
    assert!(line.contains("SG-Type-001"), "{line}");
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn render_watch_rerenders_when_the_document_changes() {
    use std::process::Stdio;
    let document = TempDocument::new(
        "render-watch",
        "~~ First\ntype: iso-standard.section.scope\n",
    );
    let out = document.directory.join("out");
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args([
            "render",
            document.path.to_str().unwrap(),
            "--target",
            "text",
            "--out",
            out.to_str().unwrap(),
            "--watch",
        ])
        .env("SELAGRAPH_WATCH_INTERVAL_MS", "50")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the watching renderer starts");
    let rendered = out.join("render-watch.txt");
    wait_until(|| {
        fs::read_to_string(&rendered)
            .map(|text| text.contains("First"))
            .unwrap_or(false)
    });
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(
        &document.path,
        "~~ Second\ntype: iso-standard.section.scope\n",
    )
    .expect("the document changes");
    wait_until(|| {
        fs::read_to_string(&rendered)
            .map(|text| text.contains("Second"))
            .unwrap_or(false)
    });
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn completions_and_help_print_scripts_and_usage_pages() {
    for (shell, marker) in [
        ("bash", "complete -F _selagraph selagraph"),
        ("zsh", "#compdef selagraph"),
        ("fish", "complete -c selagraph"),
    ] {
        let output = run(&["completions", shell]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains(marker), "{shell}: {text}");
        for token in ["check", "fmt", "explain", "mcp", "repl", "completions"] {
            assert!(text.contains(token), "{shell} misses {token}");
        }
        for flag in ["format", "diff", "watch", "expr", "slot", "model"] {
            assert!(text.contains(flag), "{shell} misses {flag}");
        }
    }
    let unknown = run(&["completions", "powershell"]);
    assert_eq!(unknown.status.code(), Some(2));

    let help = run(&["help", "check"]);
    assert_eq!(help.status.code(), Some(0), "{}", stderr(&help));
    let text = stdout(&help);
    assert!(text.contains("selagraph check"), "{text}");
    assert!(text.contains("--format"), "{text}");
    assert!(text.contains("--watch"), "{text}");

    let verb_help = run(&["check", "--help"]);
    assert_eq!(verb_help.status.code(), Some(0), "{}", stderr(&verb_help));
    assert!(stdout(&verb_help).contains("selagraph check"));

    let general = run(&["help"]);
    assert_eq!(general.status.code(), Some(0), "{}", stderr(&general));
    assert!(
        stdout(&general).contains("Document verbs"),
        "{}",
        stdout(&general)
    );

    let unknown_verb = run(&["help", "nope"]);
    assert_eq!(unknown_verb.status.code(), Some(2));
}

#[test]
fn convert_imports_asciidoc_to_a_model_fill_in_that_checks() {
    let document = TempDocument::new(
        "structure",
        "\
= Sample standard
:docnumber: 123
:language: en

== Scope

This document specifies requirements for ricefootnote:[A note.].

The defect tolerance is given in <<table1>>.

[[table1]]
.Maximum permissible defects
[cols=\"1,2\",options=\"header\"]
|===
| Defect | Maximum
| Paddy | 2,5
|===

[source,ruby]
----
puts \"Hello, world.\"
----
",
    );
    let output = run(&[
        "convert",
        document.path.to_str().unwrap(),
        "--from",
        "asciidoc",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("type: iso-standard.document"), "{text}");
    assert!(text.contains("type: iso-standard.section.scope"), "{text}");
    assert!(text.contains("title-from: iso-standard.scope"), "{text}");
    assert!(text.contains("type: table"), "{text}");
    assert!(text.contains("id: table1"), "{text}");
    assert!(text.contains("type: footnote | A note."), "{text}");
    assert!(
        text.contains("```ruby") || text.contains("surface: ruby"),
        "{text}"
    );
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));

    let converted = TempDocument::new("converted", &text);
    let check = run(&["check", converted.path.to_str().unwrap()]);
    assert_eq!(check.status.code(), Some(0), "{}", stdout(&check));
}

#[test]
fn convert_projects_sel_to_markdown_and_back() {
    let document = TempDocument::new(
        "roundtrip",
        "~~ Scope
type: iso-standard.section.scope
id: scope

See { xref(#scope) } and { type: footnote | A note. }.
",
    );
    let to_markdown = run(&[
        "convert",
        document.path.to_str().unwrap(),
        "--from",
        "sel",
        "--to",
        "markdown",
    ]);
    assert_eq!(
        to_markdown.status.code(),
        Some(0),
        "{}",
        stderr(&to_markdown)
    );
    let markdown = stdout(&to_markdown);
    assert!(markdown.contains("## Scope {#scope}"), "{markdown}");
    assert!(markdown.contains("[#scope](#scope)"), "{markdown}");
    assert!(markdown.contains("[^fn-"), "{markdown}");
    let back_document = TempDocument::new("back", &markdown);
    let to_sel = run(&[
        "convert",
        back_document.path.to_str().unwrap(),
        "--from",
        "markdown",
    ]);
    assert_eq!(to_sel.status.code(), Some(0), "{}", stderr(&to_sel));
    let sel = stdout(&to_sel);
    assert!(sel.contains("type: iso-standard.section.scope"), "{sel}");
    assert!(sel.contains("id: scope"), "{sel}");
    assert!(sel.contains("{ xref(#scope) }"), "{sel}");
    assert!(sel.contains("{ type: footnote | A note. }"), "{sel}");

    let checked = TempDocument::new("checked", &sel);
    let check = run(&["check", checked.path.to_str().unwrap()]);
    assert_eq!(check.status.code(), Some(0), "{}", stdout(&check));
}

#[test]
fn convert_reports_round_trip_differences_and_losses() {
    let document = TempDocument::new(
        "lossy",
        "~~ Scope
type: iso-standard.section.scope
id: scope

{
type: relaton.bibliographic-item
id: iso712
title: ISO 712
}
",
    );
    let output = run(&[
        "convert",
        document.path.to_str().unwrap(),
        "--from",
        "sel",
        "--to",
        "markdown",
        "--round-trip",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let errors = stderr(&output);
    assert!(errors.contains("loss: "), "{errors}");
    assert!(errors.contains("difference: "), "{errors}");
    assert!(errors.contains("class: lossy"), "{errors}");
    assert!(
        errors.contains("bibliographic item"),
        "the difference is named: {errors}"
    );
}

#[test]
fn convert_prints_and_writes_the_converted_text() {
    let input = TempDocument::new(
        "pandoc",
        "{\"pandoc-api-version\":[1,23],\"meta\":{},\"blocks\":[{\"t\":\"Header\",\"c\":[2,[{\"t\":\"Str\",\"c\":\"Scope\"}],[\"\",[],[]]]}]}",
    );
    let output = run(&[
        "convert",
        input.path.to_str().unwrap(),
        "--from",
        "pandoc-json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("type: iso-standard.section.scope"), "{text}");

    let out_path = input.directory.join("converted.sel");
    let with_out = run(&[
        "convert",
        input.path.to_str().unwrap(),
        "--from=pandoc-json",
        &format!("--out={}", out_path.display()),
    ]);
    assert_eq!(with_out.status.code(), Some(0), "{}", stderr(&with_out));
    assert!(stdout(&with_out).contains("converted.sel"));
    let written = fs::read_to_string(&out_path).expect("the converted file writes");
    assert_eq!(written, text);
}

#[test]
fn convert_handles_the_interoperability_surfaces_and_targets() {
    let document = TempDocument::new("interop", "");
    let jats_path = document.directory.join("sample.jats.xml");
    fs::write(
        &jats_path,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<article article-type="research-article" dtd-version="1.4" xmlns="http://jats.nlm.nih.gov/ns/archiving/1.4/">
  <front><article-meta><title-group><article-title>Rice article</article-title></title-group></article-meta></front>
  <body><sec id="scope"><title>Scope</title><p>This article specifies rice.</p></sec></body>
</article>
"#,
    )
    .expect("the JATS fixture writes");
    let imported = run(&["convert", jats_path.to_str().unwrap(), "--to", "sel"]);
    assert_eq!(imported.status.code(), Some(0), "{}", stderr(&imported));
    let sel = stdout(&imported);
    assert!(sel.contains("type: iso-standard.document"), "{sel}");
    assert!(sel.contains("Rice article"), "{sel}");
    assert!(sel.contains("iso-standard.section.scope"), "{sel}");

    // A generic .xml is detected by its root element.
    let plain_path = document.directory.join("plain.xml");
    fs::write(&plain_path, fs::read_to_string(&jats_path).unwrap()).unwrap();
    let detected = run(&["convert", plain_path.to_str().unwrap(), "--to", "sel"]);
    assert_eq!(detected.status.code(), Some(0), "{}", stderr(&detected));
    assert!(
        stdout(&detected).contains("Rice article"),
        "{}",
        stdout(&detected)
    );

    let sel_document = TempDocument::new("interop-sel", &sel);
    let exported = run(&[
        "convert",
        sel_document.path.to_str().unwrap(),
        "--from",
        "sel",
        "--to",
        "jats",
    ]);
    assert_eq!(exported.status.code(), Some(0), "{}", stderr(&exported));
    assert!(
        stdout(&exported).contains("<article "),
        "{}",
        stdout(&exported)
    );
    assert!(
        stdout(&exported).contains("<article-title>Rice article</article-title>"),
        "{}",
        stdout(&exported)
    );

    for (target, needle) in [
        ("aas-json", "assetAdministrationShells"),
        ("xliff", "urn:oasis:names:tc:xliff:document:2.0"),
        ("iirds", "iirds:Package"),
        ("shacl", "sh:NodeShape"),
        ("owl", "owl:Ontology"),
        ("linkml", "classes:"),
    ] {
        let projected = run(&[
            "project",
            sel_document.path.to_str().unwrap(),
            "--target",
            target,
        ]);
        assert_eq!(
            projected.status.code(),
            Some(0),
            "{target}: {}",
            stderr(&projected)
        );
        assert!(
            stdout(&projected).contains(needle),
            "{target}: {}",
            stdout(&projected)
        );
    }

    let unknown = run(&[
        "convert",
        sel_document.path.to_str().unwrap(),
        "--from",
        "nope",
    ]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(stderr(&unknown).contains("unknown surface `nope`"));
    assert!(
        stderr(&unknown).contains("niso-sts"),
        "{}",
        stderr(&unknown)
    );
}

#[test]
fn convert_reports_an_unknown_surface() {
    let document = TempDocument::new("unknown", "~~ Scope\n");
    let output = run(&["convert", document.path.to_str().unwrap(), "--from", "nope"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("unknown surface `nope`"),
        "{}",
        stderr(&output)
    );

    let help = run(&["help", "convert"]);
    assert_eq!(help.status.code(), Some(0), "{}", stderr(&help));
    assert!(
        stdout(&help).contains("selagraph convert"),
        "{}",
        stdout(&help)
    );
}

#[test]
fn convert_projects_sel_to_asciidoc() {
    let document = TempDocument::new(
        "to-asciidoc",
        "~~ Scope
type: iso-standard.section.scope
id: scope

A paragraph with { xref(#scope) }.

{
type: code
surface: ruby

puts 1
}
",
    );
    let output = run(&[
        "convert",
        document.path.to_str().unwrap(),
        "--from",
        "sel",
        "--to",
        "asciidoc",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("[[scope]]\n== Scope"), "{text}");
    assert!(text.contains("<<scope>>"), "{text}");
    assert!(text.contains("[source,ruby]"), "{text}");
    assert!(text.contains("puts 1"), "{text}");
}

// --- precise source spans ---------------------------------------------------

const SPAN_MODEL: &str = r#"lml "1.0"

models M {
  class Sample {
    attribute mass, String { cardinality 1 }
    attribute kind, String { values { general, special } }
  }
}
"#;

fn write_span_model(document: &TempDocument) {
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(document.directory.join("models/m.lml"), SPAN_MODEL).expect("the model writes");
}

fn check_diagnostics_json(path: &std::path::Path) -> Vec<serde_json::Value> {
    let output = run(&["check", "--format", "json", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    stdout(&output)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("the diagnostic line is JSON"))
        .collect()
}

#[test]
fn check_prints_source_snippets_and_structured_spans() {
    let syntax = TempDocument::new("span-syntax", "{\ntype: note\n");
    let text = stdout(&run(&["check", syntax.path.to_str().unwrap()]));
    assert!(text.contains("span-syntax.sel:1:1: SG-Lex-002"), "{text}");
    assert!(text.contains("1 | {"), "{text}");
    assert!(text.lines().any(|line| line.contains("| ^")), "{text}");
    let diagnostics = check_diagnostics_json(&syntax.path);
    assert_eq!(diagnostics[0]["code"], "SG-Lex-002");
    assert_eq!(
        diagnostics[0]["span"],
        serde_json::json!({"start": 0, "end": 1, "line": 1, "column": 1}),
        "{diagnostics:?}"
    );

    let missing = TempDocument::new(
        "span-missing",
        "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n",
    );
    write_span_model(&missing);
    let diagnostics = check_diagnostics_json(&missing.path);
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "SG-Type-002")
        .unwrap_or_else(|| panic!("expected SG-Type-002, got {diagnostics:?}"));
    let span = &diagnostic["span"];
    assert_eq!(span["line"], 4, "{diagnostic}");
    assert_eq!(span["column"], 7, "{diagnostic}");
    let start = span["start"].as_u64().unwrap() as usize;
    let end = span["end"].as_u64().unwrap() as usize;
    let source = fs::read_to_string(&missing.path).unwrap();
    assert_eq!(&source[start..end], "m.sample");
    let text = stdout(&run(&["check", missing.path.to_str().unwrap()]));
    assert!(text.contains("4 | type: m.sample"), "{text}");
    assert!(text.contains("^^^^^^^^"), "{text}");

    let constraint = TempDocument::new(
        "span-constraint",
        "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\nkind: other\n",
    );
    write_span_model(&constraint);
    let diagnostics = check_diagnostics_json(&constraint.path);
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "SG-Type-004")
        .unwrap_or_else(|| panic!("expected SG-Type-004, got {diagnostics:?}"));
    let span = &diagnostic["span"];
    let start = span["start"].as_u64().unwrap() as usize;
    let end = span["end"].as_u64().unwrap() as usize;
    let source = fs::read_to_string(&constraint.path).unwrap();
    assert_eq!(&source[start..end], "other", "{diagnostic}");
    assert_eq!(span["line"], 6, "{diagnostic}");

    let static_check = TempDocument::new(
        "span-static",
        "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = 1 + \"a\"\n",
    );
    let diagnostics = check_diagnostics_json(&static_check.path);
    assert_eq!(diagnostics[0]["code"], "SG-Type-001");
    let span = &diagnostics[0]["span"];
    let start = span["start"].as_u64().unwrap() as usize;
    let end = span["end"].as_u64().unwrap() as usize;
    let source = fs::read_to_string(&static_check.path).unwrap();
    assert_eq!(&source[start..end], "1 + \"a\"", "{diagnostics:?}");
    assert_eq!(span["line"], 4, "{diagnostics:?}");
    assert_eq!(span["column"], 10, "{diagnostics:?}");
    let text = stdout(&run(&["check", static_check.path.to_str().unwrap()]));
    assert!(text.contains("4 | Value: = 1 + \"a\""), "{text}");
    assert!(text.lines().any(|line| line.contains("^^^^^^^")), "{text}");
}

#[test]
fn lsp_publishes_exact_ranges_for_the_diagnostic_kinds() {
    use std::process::Stdio;
    let document = TempDocument::new("lsp-spans", "x\n");
    write_span_model(&document);
    let uri = format!("file://{}", document.path.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let _ = lsp_read(&mut reader);

    for (offset, (source, code, start, end)) in [
        (
            "{\ntype: note\n",
            "SG-Lex-002",
            serde_json::json!({"line": 0, "character": 0}),
            serde_json::json!({"line": 0, "character": 1}),
        ),
        (
            "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n",
            "SG-Type-002",
            serde_json::json!({"line": 3, "character": 6}),
            serde_json::json!({"line": 3, "character": 14}),
        ),
        (
            "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\nkind: other\n",
            "SG-Type-004",
            serde_json::json!({"line": 5, "character": 6}),
            serde_json::json!({"line": 5, "character": 11}),
        ),
        (
            "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = 1 + \"a\"\n",
            "SG-Type-001",
            serde_json::json!({"line": 3, "character": 9}),
            serde_json::json!({"line": 3, "character": 16}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let version = offset as i64 + 1;
        lsp_send(
            &mut stdin,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {"textDocument": {"uri": uri, "languageId": "selagraph", "version": version, "text": source}}
            }),
        );
        let published = lsp_read(&mut reader);
        assert_eq!(published["method"], "textDocument/publishDiagnostics");
        let diagnostics = published["params"]["diagnostics"]
            .as_array()
            .expect("diagnostics are an array");
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic["code"] == code)
            .unwrap_or_else(|| panic!("expected {code} for {source:?}, got {published}"));
        assert_eq!(diagnostic["range"]["start"], start, "{code}: {diagnostic}");
        assert_eq!(diagnostic["range"]["end"], end, "{code}: {diagnostic}");
    }

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

fn localized_diagnostic_json(output: &Output) -> serde_json::Value {
    let text = stdout(output);
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_else(|| panic!("a diagnostic line is printed: {text}"));
    serde_json::from_str(line).expect("the diagnostic line is JSON")
}

#[test]
fn check_localizes_diagnostics_in_japanese_and_keeps_the_stable_fields() {
    let japanese = TempDocument::new(
        "check-locale-ja",
        "locale: \"ja\"\n\nuse rice\n\n{\ntype: rice.sample\nid: s1\n}\n",
    );
    let english = TempDocument::new(
        "check-locale-en",
        "use rice\n\n{\ntype: rice.sample\nid: s1\n}\n",
    );
    let jp_path = japanese.path.to_str().unwrap();
    let en_path = english.path.to_str().unwrap();

    // The document's own locale selects the catalogue.
    let jp = run(&["check", "--format", "json", jp_path]);
    assert_eq!(jp.status.code(), Some(1), "{}", stderr(&jp));
    let jp = localized_diagnostic_json(&jp);
    assert_eq!(jp["code"], "SG-Type-002");
    assert_eq!(jp["path"], "document.#s1");
    assert_eq!(jp["slot"], "mass");
    let jp_message = jp["message"].as_str().expect("a message");
    assert!(jp_message.contains("必須スロット"), "{jp}");
    assert!(jp_message.contains("mass"), "{jp}");

    // The English diagnostic keeps its code, path and slot.
    let en = run(&["check", "--format", "json", en_path]);
    assert_eq!(en.status.code(), Some(1), "{}", stderr(&en));
    let en = localized_diagnostic_json(&en);
    assert_eq!(en["code"], jp["code"]);
    assert_eq!(en["path"], jp["path"]);
    assert_eq!(en["slot"], jp["slot"]);
    assert_ne!(en["message"], jp["message"]);
    let en_message = en["message"].as_str().expect("a message");
    assert!(en_message.contains("required slot"), "{en}");
    assert!(en_message.contains("mass"), "{en}");

    // `--locale ja` localizes an English document.
    let flagged = run(&["check", "--locale", "ja", "--format", "json", en_path]);
    assert_eq!(flagged.status.code(), Some(1), "{}", stderr(&flagged));
    let flagged = localized_diagnostic_json(&flagged);
    assert_eq!(flagged["code"], en["code"]);
    assert_eq!(flagged["path"], en["path"]);
    assert_eq!(flagged["slot"], en["slot"]);
    assert!(
        flagged["message"]
            .as_str()
            .unwrap_or("")
            .contains("必須スロット"),
        "{flagged}"
    );

    // `--locale en` localizes a Japanese document back to English.
    let overridden = run(&["check", "--locale=en", "--format", "json", jp_path]);
    assert_eq!(overridden.status.code(), Some(1), "{}", stderr(&overridden));
    let overridden = localized_diagnostic_json(&overridden);
    assert_eq!(overridden["code"], jp["code"]);
    assert_eq!(overridden["path"], jp["path"]);
    assert!(
        overridden["message"]
            .as_str()
            .unwrap_or("")
            .contains("required slot"),
        "{overridden}"
    );

    // The text format prints the localized message with the stable code.
    let text = run(&["check", "--locale", "ja", en_path]);
    assert_eq!(text.status.code(), Some(1), "{}", stderr(&text));
    let printed = stdout(&text);
    assert!(printed.contains("SG-Type-002"), "{printed}");
    assert!(printed.contains("必須スロット"), "{printed}");
}

#[test]
fn check_localizes_the_message_and_keeps_the_span_of_a_syntax_diagnostic() {
    let broken = TempDocument::new("check-locale-lex", "{\ntype: note\n");
    let path = broken.path.to_str().unwrap();

    let jp = run(&["check", "--locale", "ja", "--format", "json", path]);
    assert_eq!(jp.status.code(), Some(1), "{}", stderr(&jp));
    let jp = localized_diagnostic_json(&jp);
    assert_eq!(jp["code"], "SG-Lex-002");
    assert_eq!(jp["span"]["line"], 1, "{jp}");
    let jp_message = jp["message"].as_str().expect("a message");
    assert!(jp_message.starts_with("line 1: "), "{jp}");
    assert!(jp_message.contains("波括弧"), "{jp}");

    let en = run(&["check", "--format", "json", path]);
    let en = localized_diagnostic_json(&en);
    assert_eq!(en["code"], jp["code"]);
    assert_eq!(en["path"], jp["path"]);
    assert_eq!(en["span"], jp["span"]);
    let en_message = en["message"].as_str().expect("a message");
    assert!(
        en_message.starts_with("line 1: a brace block is opened and not closed"),
        "{en}"
    );

    let sarif = run(&["check", "--locale", "ja", "--format", "sarif", path]);
    assert_eq!(sarif.status.code(), Some(1), "{}", stderr(&sarif));
    let document: serde_json::Value =
        serde_json::from_str(&stdout(&sarif)).expect("the SARIF output is JSON");
    let result = &document["runs"][0]["results"][0];
    assert_eq!(result["ruleId"], "SG-Lex-002");
    assert!(
        result["message"]["text"]
            .as_str()
            .unwrap_or("")
            .contains("波括弧"),
        "{result}"
    );
    assert_eq!(
        result["locations"][0]["physicalLocation"]["region"]["startLine"], 1,
        "{result}"
    );
}

#[test]
fn evaluate_and_parse_accept_the_locale_flag() {
    let broken = TempDocument::new("locale-verbs", "{\ntype: note\n");
    let path = broken.path.to_str().unwrap();
    for verb in ["parse", "evaluate"] {
        let output = run(&[verb, "--locale", "ja", path]);
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        let errors = stderr(&output);
        assert!(errors.contains("SG-Lex-002"), "{errors}");
        assert!(errors.contains("波括弧"), "{errors}");
        assert!(errors.contains("line 1: "), "{errors}");
    }
}

#[test]
fn lsp_localizes_diagnostics_from_the_initialize_locale_setting() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"initializationOptions": {"locale": "ja"}}
        }),
    );
    let response = lsp_read(&mut reader);
    assert_eq!(response["id"], 1);

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": "file:///tmp/selagraph-lsp-locale.sel", "languageId": "selagraph", "version": 1, "text": "{\ntype: note\n"}}
        }),
    );
    let diagnostics = lsp_read(&mut reader);
    assert_eq!(diagnostics["method"], "textDocument/publishDiagnostics");
    let diagnostic = &diagnostics["params"]["diagnostics"][0];
    assert_eq!(diagnostic["code"], "SG-Lex-002");
    let message = diagnostic["message"].as_str().expect("a message");
    assert!(message.starts_with("line 1: "), "{diagnostic}");
    assert!(message.contains("波括弧"), "{diagnostic}");
    assert_eq!(
        diagnostic["range"]["start"]["line"], 0,
        "the span stays stable: {diagnostic}"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    );
    let _ = child.wait();
}

#[test]
fn lsp_localizes_diagnostics_in_the_document_locale() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let _ = lsp_read(&mut reader);

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": "file:///tmp/selagraph-lsp-locale-doc.sel",
                "languageId": "selagraph",
                "version": 1,
                "text": "locale: \"ja\"\n\nuse rice\n\n{\ntype: rice.sample\nid: s1\n}\n"
            }}
        }),
    );
    let diagnostics = lsp_read(&mut reader);
    assert_eq!(diagnostics["method"], "textDocument/publishDiagnostics");
    let diagnostic = &diagnostics["params"]["diagnostics"][0];
    assert_eq!(diagnostic["code"], "SG-Type-002");
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap_or("")
            .contains("必須スロット"),
        "{diagnostic}"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    );
    let _ = child.wait();
}

const RECOMMENDED_CLAUSE: &str =
    "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n";
const NORMATIVE_CLAUSE: &str = "{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n";
const MAY_CLAUSE: &str = "{\ntype: probe.clause\nid: clause-7\nobligation: may\n}\n";

#[test]
fn diff_reports_identical_documents_with_exit_zero() {
    let left = TempDocument::new("diff-identical-left", RECOMMENDED_CLAUSE);
    let right = TempDocument::new("diff-identical-right", RECOMMENDED_CLAUSE);
    let left_path = left.path.to_str().unwrap();
    let right_path = right.path.to_str().unwrap();

    let output = run(&["diff", left_path, right_path]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));

    let json = run(&["diff", "--format", "json", left_path, right_path]);
    assert_eq!(json.status.code(), Some(0), "{}", stderr(&json));
    assert_eq!(stdout(&json).trim(), "{\"diff\":[]}");

    let canonical = run(&["diff", "--canonical", left_path, right_path]);
    assert_eq!(canonical.status.code(), Some(0), "{}", stderr(&canonical));
    assert_eq!(stdout(&canonical), stdout(&json));
    assert_eq!(stdout(&canonical).trim(), "{\"diff\":[]}");
}

#[test]
fn diff_reports_slot_node_and_content_changes_in_canonical_order() {
    let left = TempDocument::new(
        "diff-changes-left",
        "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\ntags: [a, b]\n}\n\n{\ntype: probe.clause\nid: clause-8\n}\n",
    );
    let right = TempDocument::new(
        "diff-changes-right",
        "{\ntype: probe.clause\nid: clause-7\nobligation: normative\ntags: [b, a]\n}\n\n{\ntype: probe.clause\nid: clause-9\n}\n",
    );
    let left_path = left.path.to_str().unwrap();
    let right_path = right.path.to_str().unwrap();

    let output = run(&["diff", left_path, right_path]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "node-removed target: document.#clause-8\n\
slot-changed target: document.#clause-7 slot: obligation from: \"recommended\" to: \"normative\"\n\
slot-changed target: document.#clause-7 slot: tags from: [\"a\",\"b\"] to: [\"b\",\"a\"]\n\
node-added target: document.#clause-9 type: probe.clause\n"
    );

    let json = run(&["diff", "--format", "json", left_path, right_path]);
    assert_eq!(json.status.code(), Some(1), "{}", stderr(&json));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&json).trim()).expect("the canonical diff is JSON");
    let entries = value["diff"].as_array().expect("the diff is a list");
    assert_eq!(entries.len(), 4, "{value}");
    assert_eq!(entries[0]["kind"], "node-removed");
    assert_eq!(entries[0]["target"], "document.#clause-8");
    assert_eq!(entries[1]["kind"], "slot-changed");
    assert_eq!(entries[1]["slot"], "obligation");
    assert_eq!(entries[1]["from"], "recommended");
    assert_eq!(entries[1]["to"], "normative");
    assert_eq!(entries[2]["slot"], "tags");
    assert_eq!(entries[2]["from"], serde_json::json!(["a", "b"]));
    assert_eq!(entries[2]["to"], serde_json::json!(["b", "a"]));
    assert_eq!(entries[3]["kind"], "node-added");
    assert_eq!(entries[3]["target"], "document.#clause-9");
    assert_eq!(entries[3]["type"], "probe.clause");

    // The same two documents produce the same canonical diff on every run.
    let again = run(&["diff", "--format", "json", left_path, right_path]);
    assert_eq!(stdout(&again), stdout(&json));
    let canonical = run(&["diff", "--canonical", left_path, right_path]);
    assert_eq!(stdout(&canonical), stdout(&json));
}

#[test]
fn diff_reports_a_content_change() {
    let left = TempDocument::new("diff-content-left", "{\ntype: note\n\nA.\n}\n");
    let right = TempDocument::new("diff-content-right", "{\ntype: note\n\nB.\n}\n");
    let output = run(&[
        "diff",
        left.path.to_str().unwrap(),
        right.path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(stdout(&output), "content-changed target: document.note\n");
}

#[test]
fn diff_reports_document_errors_and_differing_root_types() {
    let broken = TempDocument::new("diff-broken", "{\ntype: note\n");
    let good = TempDocument::new("diff-good", RECOMMENDED_CLAUSE);
    let output = run(&[
        "diff",
        broken.path.to_str().unwrap(),
        good.path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("SG-Lex-002"),
        "{}",
        stderr(&output)
    );
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));

    let left = TempDocument::new("diff-root-left", "Body.\n");
    let right = TempDocument::new("diff-root-right", "type: other-root\n\nBody.\n");
    let output = run(&[
        "diff",
        left.path.to_str().unwrap(),
        right.path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    assert!(
        stderr(&output).contains("SG-Diff-004"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn diff_rejects_bad_usage() {
    let left = TempDocument::new("diff-usage-left", RECOMMENDED_CLAUSE);
    let right = TempDocument::new("diff-usage-right", NORMATIVE_CLAUSE);
    let left_path = left.path.to_str().unwrap();
    let right_path = right.path.to_str().unwrap();
    for args in [
        vec!["diff"],
        vec!["diff", left_path],
        vec!["diff", left_path, right_path, right_path],
        vec!["diff", left_path, right_path, "--format", "xml"],
        vec!["diff", left_path, right_path, "--format"],
        vec!["diff", left_path, right_path, "--out", "merged.sel"],
        vec!["diff", left_path, right_path, "--nope"],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).starts_with("usage: selagraph diff "),
            "{args:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn merge_applies_the_changes_of_both_sides_when_they_do_not_conflict() {
    let base = TempDocument::new(
        "merge-clean-base",
        "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\ntitle: A\n}\n",
    );
    let ours = TempDocument::new(
        "merge-clean-ours",
        "{\ntype: probe.clause\nid: clause-7\nobligation: normative\ntitle: A\n}\n",
    );
    let theirs = TempDocument::new(
        "merge-clean-theirs",
        "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\ntitle: B\n}\n",
    );
    let base_path = base.path.to_str().unwrap();
    let ours_path = ours.path.to_str().unwrap();
    let theirs_path = theirs.path.to_str().unwrap();

    let output = run(&["merge", base_path, ours_path, theirs_path]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("obligation: normative"), "{text}");
    assert!(text.contains("title: B"), "{text}");
    assert!(!text.contains("conflict"), "{text}");
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));

    let json = run(&[
        "merge",
        "--format",
        "json",
        base_path,
        ours_path,
        theirs_path,
    ]);
    assert_eq!(json.status.code(), Some(0), "{}", stderr(&json));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&json).trim()).expect("the merged document is JSON");
    assert_eq!(value["type"], "document");
    let clause = &value["content"][0];
    assert_eq!(clause["id"], "clause-7");
    assert_eq!(clause["slots"]["obligation"], "normative");
    assert_eq!(clause["slots"]["title"], "B");
    assert!(
        value["content"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["type"] != "conflict"),
        "{value}"
    );
}

#[test]
fn merge_reports_a_conflict_with_both_sides_and_writes_nothing() {
    let base = TempDocument::new("merge-conflict-base", RECOMMENDED_CLAUSE);
    let ours = TempDocument::new("merge-conflict-ours", NORMATIVE_CLAUSE);
    let theirs = TempDocument::new("merge-conflict-theirs", MAY_CLAUSE);
    let base_path = base.path.to_str().unwrap();
    let ours_path = ours.path.to_str().unwrap();
    let theirs_path = theirs.path.to_str().unwrap();

    let output = run(&["merge", base_path, ours_path, theirs_path]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "conflict conflict-1 target: document.#clause-7 slot: obligation ours: \"normative\" theirs: \"may\"\n"
    );

    let json = run(&[
        "merge",
        "--format",
        "json",
        base_path,
        ours_path,
        theirs_path,
    ]);
    assert_eq!(json.status.code(), Some(1), "{}", stderr(&json));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&json).trim()).expect("the conflict report is JSON");
    let conflicts = value["conflicts"].as_array().expect("a conflict list");
    assert_eq!(conflicts.len(), 1, "{value}");
    assert_eq!(conflicts[0]["id"], "conflict-1");
    assert_eq!(conflicts[0]["target"], "document.#clause-7");
    assert_eq!(conflicts[0]["slot"], "obligation");
    assert_eq!(conflicts[0]["ours"], "normative");
    assert_eq!(conflicts[0]["theirs"], "may");
    assert!(conflicts[0]["resolution"].is_null(), "{value}");

    // A merge with conflicts writes nothing to --out.
    let out = base.directory.join("merged.json");
    let output = run(&[
        "merge",
        "--out",
        out.to_str().unwrap(),
        base_path,
        ours_path,
        theirs_path,
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(!out.exists(), "a merge with conflicts must write nothing");
}

#[test]
fn merge_policies_resolve_a_conflict_and_record_the_resolution() {
    let base = TempDocument::new("merge-policy-base", RECOMMENDED_CLAUSE);
    let ours = TempDocument::new("merge-policy-ours", NORMATIVE_CLAUSE);
    let theirs = TempDocument::new("merge-policy-theirs", MAY_CLAUSE);
    let base_path = base.path.to_str().unwrap();
    let ours_path = ours.path.to_str().unwrap();
    let theirs_path = theirs.path.to_str().unwrap();

    for (policy, expected) in [
        ("ours", serde_json::json!("normative")),
        ("theirs", serde_json::json!("may")),
        ("both", serde_json::json!(["normative", "may"])),
    ] {
        let output = run(&[
            "merge",
            "--policy",
            policy,
            "--format",
            "json",
            base_path,
            ours_path,
            theirs_path,
        ]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{policy}: {}",
            stderr(&output)
        );
        let value: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("the merged document is JSON");
        let clause = &value["content"][0];
        assert_eq!(clause["slots"]["obligation"], expected, "{policy}: {value}");
        let conflict = value["content"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["type"] == "conflict")
            .unwrap_or_else(|| panic!("{policy}: the conflict node is recorded: {value}"));
        assert_eq!(conflict["id"], "conflict-1");
        assert_eq!(conflict["slots"]["resolution"], policy, "{value}");
        assert_eq!(conflict["slots"]["ours"], "normative");
        assert_eq!(conflict["slots"]["theirs"], "may");
        assert!(
            stderr(&output).contains("resolved conflict conflict-1"),
            "{policy}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains(&format!("policy: {policy}")),
            "{policy}: {}",
            stderr(&output)
        );
    }

    let unknown = run(&[
        "merge",
        "--policy",
        "mine",
        base_path,
        ours_path,
        theirs_path,
    ]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(
        stderr(&unknown).starts_with("usage: selagraph merge "),
        "{}",
        stderr(&unknown)
    );
}

#[test]
fn merge_reports_a_removal_against_a_change_as_a_conflict() {
    let base = TempDocument::new("merge-removal-base", RECOMMENDED_CLAUSE);
    let ours = TempDocument::new("merge-removal-ours", "");
    let theirs = TempDocument::new("merge-removal-theirs", NORMATIVE_CLAUSE);
    let output = run(&[
        "merge",
        base.path.to_str().unwrap(),
        ours.path.to_str().unwrap(),
        theirs.path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "conflict conflict-1 target: document.#clause-7 slot: obligation ours: null theirs: \"normative\"\n"
    );
}

#[test]
fn merge_writes_the_merged_document_to_out() {
    let base = TempDocument::new("merge-out-base", RECOMMENDED_CLAUSE);
    let ours = TempDocument::new("merge-out-ours", NORMATIVE_CLAUSE);
    let theirs = TempDocument::new("merge-out-theirs", RECOMMENDED_CLAUSE);
    let base_path = base.path.to_str().unwrap();
    let ours_path = ours.path.to_str().unwrap();
    let theirs_path = theirs.path.to_str().unwrap();

    let out = base.directory.join("merged.json");
    let output = run(&[
        "merge",
        "--out",
        out.to_str().unwrap(),
        "--format",
        "json",
        base_path,
        ours_path,
        theirs_path,
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), out.to_str().unwrap());
    let written = fs::read_to_string(&out).expect("the merged document is written");
    let value: serde_json::Value =
        serde_json::from_str(&written).expect("the merged document is canonical JSON");
    assert_eq!(value["content"][0]["slots"]["obligation"], "normative");

    // Without --out the same document prints on standard output.
    let printed = run(&[
        "merge",
        "--format",
        "json",
        base_path,
        ours_path,
        theirs_path,
    ]);
    assert_eq!(stdout(&printed).trim(), written.trim());

    let text_out = base.directory.join("merged.txt");
    let text = run(&[
        "merge",
        "--out",
        text_out.to_str().unwrap(),
        base_path,
        ours_path,
        theirs_path,
    ]);
    assert_eq!(text.status.code(), Some(0), "{}", stderr(&text));
    let written_text = fs::read_to_string(&text_out).expect("the merged text is written");
    assert!(
        written_text.contains("obligation: normative"),
        "{written_text}"
    );
}

#[test]
fn merge_reports_a_side_with_a_different_root_type() {
    let base = TempDocument::new("merge-root-base", RECOMMENDED_CLAUSE);
    let ours = TempDocument::new("merge-root-ours", "type: other-root\n\nBody.\n");
    let theirs = TempDocument::new("merge-root-theirs", RECOMMENDED_CLAUSE);
    let out = base.directory.join("merged.json");
    let output = run(&[
        "merge",
        "--out",
        out.to_str().unwrap(),
        base.path.to_str().unwrap(),
        ours.path.to_str().unwrap(),
        theirs.path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    assert!(
        stderr(&output).contains("SG-Diff-004"),
        "{}",
        stderr(&output)
    );
    assert!(
        !out.exists(),
        "no document is written for an incomparable side"
    );
}

#[test]
fn merge_rejects_bad_usage() {
    let base = TempDocument::new("merge-usage-base", RECOMMENDED_CLAUSE);
    let ours = TempDocument::new("merge-usage-ours", NORMATIVE_CLAUSE);
    let theirs = TempDocument::new("merge-usage-theirs", MAY_CLAUSE);
    let base_path = base.path.to_str().unwrap();
    let ours_path = ours.path.to_str().unwrap();
    let theirs_path = theirs.path.to_str().unwrap();
    for args in [
        vec!["merge"],
        vec!["merge", base_path, ours_path],
        vec!["merge", base_path, ours_path, theirs_path, theirs_path],
        vec![
            "merge",
            base_path,
            ours_path,
            theirs_path,
            "--format",
            "xml",
        ],
        vec!["merge", base_path, ours_path, theirs_path, "--out"],
        vec!["merge", base_path, ours_path, theirs_path, "--nope"],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).starts_with("usage: selagraph merge "),
            "{args:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn review_lists_annotations_and_validates_their_states() {
    let document = TempDocument::new(
        "review-valid",
        "{\ntype: review\nid: review-1\ntarget: #change-1\nstate: accepted\ntext: The obligation should stay recommended.\n}\n\nreview(name: ISO, date: 20170101) {\n  target: #change-1\n  state: open\n  text: Keep it.\n}\n",
    );
    let path = document.path.to_str().unwrap();
    let output = run(&["review", path]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].starts_with("review document.#review-1"), "{text}");
    assert!(lines[0].contains("state: \"accepted\""), "{text}");
    assert!(lines[0].contains("target: \"#change-1\""), "{text}");
    assert!(lines[1].contains("reviewer: \"ISO\""), "{text}");
    assert!(lines[1].contains("date: \"20170101\""), "{text}");
    assert!(lines[1].contains("state: \"open\""), "{text}");

    let json = run(&["review", "--format", "json", path]);
    assert_eq!(json.status.code(), Some(0), "{}", stderr(&json));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&json).trim()).expect("the review report is JSON");
    let reviews = value["reviews"].as_array().expect("a review list");
    assert_eq!(reviews.len(), 2, "{value}");
    assert_eq!(reviews[0]["path"], "document.#review-1");
    assert_eq!(reviews[0]["state"], "accepted");
    assert_eq!(reviews[1]["reviewer"], "ISO");
    assert_eq!(reviews[1]["date"], "20170101");
    assert_eq!(reviews[1]["state"], "open");
}

#[test]
fn review_reports_a_state_outside_the_four_states() {
    let document = TempDocument::new(
        "review-invalid",
        "{\ntype: review\nid: review-1\ntarget: #change-1\nstate: pending\ntext: A note.\n}\n",
    );
    let path = document.path.to_str().unwrap();
    let output = run(&["review", path]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("state: \"pending\""),
        "{}",
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("SG-Diff-003"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn the_change_verbs_have_help_pages() {
    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    let text = stdout(&help);
    for verb in ["diff", "merge", "review"] {
        assert!(text.contains(verb), "help misses {verb}: {text}");
    }
    for verb in ["diff", "merge", "review"] {
        let output = run(&[verb, "--help"]);
        assert_eq!(output.status.code(), Some(0), "{verb}: {}", stderr(&output));
        assert!(
            stdout(&output).starts_with(&format!("selagraph {verb} ")),
            "{verb}: {}",
            stdout(&output)
        );
        let via_help = run(&["help", verb]);
        assert_eq!(via_help.status.code(), Some(0));
        assert_eq!(stdout(&via_help), stdout(&output));
    }
}

#[test]
fn convert_detects_the_surface_from_the_file_extension() {
    let holder = TempDocument::new(
        "surface-convert",
        "~~ Scope\ntype: iso-standard.section.scope\n",
    );
    let markdown = holder.directory.join("guide.md");
    fs::write(&markdown, "## Scope\n\nBody.\n").expect("the Markdown document writes");
    let output = run(&["convert", markdown.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("type: iso-standard.section.scope"), "{text}");

    let plain = holder.directory.join("notes.txt");
    fs::write(&plain, "Scope\n").expect("the text file writes");
    let output = run(&["convert", plain.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("pass --from"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn check_reads_a_document_through_its_surface() {
    let holder = TempDocument::new(
        "surface-check",
        "~~ Scope\ntype: iso-standard.section.scope\n",
    );
    let rst = holder.directory.join("guide.rst");
    fs::write(&rst, "Scope\n=====\n\nBody.\n").expect("the RST document writes");
    let output = run(&["check", rst.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
}

#[test]
fn import_prints_the_canonical_lml_and_a_json_report() {
    let document = TempDocument::new("import-lml", "");
    let lml_path = document.directory.join("sample.lml");
    fs::write(
        &lml_path,
        "lml \"1.0\"\n\nclass Sample {\n  attribute name, String\n}\n",
    )
    .expect("the model writes");
    let output = run(&["import", lml_path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("class Sample"),
        "{}",
        stdout(&output)
    );
    let report = run(&["import", lml_path.to_str().unwrap(), "--json"]);
    assert_eq!(report.status.code(), Some(0), "{}", stderr(&report));
    let value: serde_json::Value = serde_json::from_str(&stdout(&report)).expect("JSON report");
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["fixed_point"], true, "{value}");
    assert_eq!(value["is_canonical"], true, "{value}");
    assert!(
        value["coverage"]["classes"].as_u64().unwrap() >= 1,
        "{value}"
    );
}

#[test]
fn export_emits_canonical_lml_for_a_document() {
    let document = TempDocument::new("export", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&["export", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.starts_with("lml \"1.0\""), "{text}");
    assert!(text.contains("iso-standard.section.scope"), "{text}");
    let report = run(&["export", document.path.to_str().unwrap(), "--json"]);
    assert_eq!(report.status.code(), Some(0), "{}", stderr(&report));
    let value: serde_json::Value = serde_json::from_str(&stdout(&report)).expect("JSON report");
    assert_eq!(value["fixed_point"], true, "{value}");
}

#[test]
fn profile_lists_inspects_validates_and_publishes_the_profiles() {
    let list = run(&["profile", "list"]);
    assert_eq!(list.status.code(), Some(0), "{}", stderr(&list));
    let value: serde_json::Value = serde_json::from_str(&stdout(&list)).expect("JSON list");
    assert_eq!(value["count"], 2, "{value}");
    let info = run(&["profile", "info", "primmel"]);
    assert_eq!(info.status.code(), Some(0), "{}", stderr(&info));
    let value: serde_json::Value = serde_json::from_str(&stdout(&info)).expect("JSON info");
    assert_eq!(value["profile"]["namespace"], "primmel", "{value}");
    assert_eq!(value["capabilities"]["delegated"], true, "{value}");
    let model = run(&["profile", "model", "selm"]);
    assert_eq!(model.status.code(), Some(0), "{}", stderr(&model));
    assert!(stdout(&model).contains("models Selm"), "{}", stdout(&model));
    let manifest = run(&["profile", "manifest", "selm"]);
    assert_eq!(manifest.status.code(), Some(0), "{}", stderr(&manifest));
    let manifest_text = stdout(&manifest);
    assert!(
        manifest_text.contains("require \"selm/1.0\""),
        "{manifest_text}"
    );
    assert!(
        manifest_text.contains("selm::Profile \"selm\""),
        "{manifest_text}"
    );

    let document = TempDocument::new("profile-validate", "");
    let manifest_path = document.directory.join("manifest.lml");
    fs::write(
        &manifest_path,
        "lml \"1.0\"\n\nselm::Profile {\n  name = \"selm\"\n  version = \"1.0\"\n  namespace = \"selm\"\n  uri = \"https://www.selagraph.org/ns/selm#\"\n  evaluator = \"selagraph\"\n  constructs = [\"region\"]\n}\n",
    )
    .expect("the manifest writes");
    let validated = run(&["profile", "validate", manifest_path.to_str().unwrap()]);
    assert_eq!(validated.status.code(), Some(0), "{}", stderr(&validated));
    let value: serde_json::Value = serde_json::from_str(&stdout(&validated)).expect("report");
    assert_eq!(value["ok"], true, "{value}");
}

#[test]
fn evaluator_degrades_explicitly_when_unavailable() {
    let document = TempDocument::new("evaluator", "");
    let lml_path = document.directory.join("package.lml");
    fs::write(
        &lml_path,
        "lml \"1.0\"\n\nprimmel::Requirement \"r1\" {\n  title = \"Must hold\"\n}\n",
    )
    .expect("the package writes");
    let output = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args([
            "evaluator",
            "check",
            "--provider",
            "external:unconfigured",
            lml_path.to_str().unwrap(),
        ])
        .env_remove("SELAGRAPH_EVALUATOR")
        .env_remove("SELAGRAPH_PRIMMEL_EVALUATOR")
        .output()
        .expect("the binary runs");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("JSON outcome");
    assert_eq!(value["status"], "degraded", "{value}");
    assert_eq!(value["results"], serde_json::Value::Null, "{value}");
    assert_eq!(
        value["diagnostics"][0]["code"], "SG-Evaluator-001",
        "{value}"
    );
}

#[test]
fn lsp_serves_references_semantic_tokens_inlay_hints_links_and_workspace_symbols() {
    use std::process::Stdio;
    let document = TempDocument::new(
        "lsp-complete",
        "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\n\nThe mass is #scope.\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(
        document.directory.join("models/m.lml"),
        "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n    attribute moisture, String\n  }\n}\n",
    )
    .expect("the model writes");
    let uri = format!("file://{}", document.path.display());
    let root_uri = format!("file://{}", document.directory.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"rootUri": root_uri}
        }),
    );
    let capabilities = lsp_read(&mut reader);
    let server = &capabilities["result"]["capabilities"];
    assert_eq!(
        server["referencesProvider"],
        serde_json::json!(true),
        "{capabilities}"
    );
    assert_eq!(
        server["inlayHintProvider"],
        serde_json::json!(true),
        "{capabilities}"
    );
    assert_eq!(
        server["workspaceSymbolProvider"],
        serde_json::json!(true),
        "{capabilities}"
    );
    assert_eq!(
        server["documentLinkProvider"]["resolveProvider"],
        serde_json::json!(false),
        "{capabilities}"
    );
    assert_eq!(
        server["semanticTokensProvider"]["full"],
        serde_json::json!(true),
        "{capabilities}"
    );
    assert!(
        server["semanticTokensProvider"]["legend"]["tokenTypes"]
            .as_array()
            .is_some_and(|types| types.iter().any(|name| name == "variable")),
        "{capabilities}"
    );

    let source = fs::read_to_string(&document.path).expect("the document reads");
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "languageId": "selagraph", "version": 1, "text": source}}
        }),
    );
    let opened = lsp_read(&mut reader);
    assert_eq!(opened["method"], "textDocument/publishDiagnostics");

    let request = |id: u64, method: &str, params: serde_json::Value| serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});

    // References: the `id:` declaration and the `#scope` reference.
    lsp_send(
        &mut stdin,
        &request(
            2,
            "textDocument/references",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "position": {"line": 4, "character": 5},
                "context": {"includeDeclaration": true}
            }),
        ),
    );
    let references = lsp_read(&mut reader);
    let locations = references["result"]
        .as_array()
        .unwrap_or_else(|| panic!("references are an array: {references}"));
    assert_eq!(locations.len(), 2, "{references}");
    let lines: Vec<u64> = locations
        .iter()
        .map(|location| location["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert!(lines.contains(&4), "{references}");
    assert!(lines.contains(&8), "{references}");

    // Semantic tokens: a multiple of the five-integer encoding.
    lsp_send(
        &mut stdin,
        &request(
            3,
            "textDocument/semanticTokens/full",
            serde_json::json!({"textDocument": {"uri": uri}}),
        ),
    );
    let semantic = lsp_read(&mut reader);
    let data = semantic["result"]["data"]
        .as_array()
        .unwrap_or_else(|| panic!("semantic tokens carry data: {semantic}"));
    assert!(!data.is_empty(), "{semantic}");
    assert_eq!(data.len() % 5, 0, "{semantic}");

    // Inlay hints: the class of the type and the slot type.
    lsp_send(
        &mut stdin,
        &request(
            4,
            "textDocument/inlayHint",
            serde_json::json!({"textDocument": {"uri": uri}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 8, "character": 0}}}),
        ),
    );
    let hints = lsp_read(&mut reader);
    let labels: Vec<&str> = hints["result"]
        .as_array()
        .unwrap_or_else(|| panic!("hints are an array: {hints}"))
        .iter()
        .filter_map(|hint| hint["label"].as_str())
        .collect();
    assert!(labels.contains(&"class Sample"), "{hints}");
    assert!(labels.contains(&": String"), "{hints}");

    // Document links: the model import path links to the model file.
    lsp_send(
        &mut stdin,
        &request(
            5,
            "textDocument/documentLink",
            serde_json::json!({"textDocument": {"uri": uri}}),
        ),
    );
    let links = lsp_read(&mut reader);
    let links = links["result"]
        .as_array()
        .unwrap_or_else(|| panic!("links are an array: {links}"));
    assert_eq!(links.len(), 1, "{links:?}");
    let target = links[0]["target"].as_str().unwrap_or("");
    assert!(
        target.ends_with("models/m.lml") || target.ends_with("models\\m.lml"),
        "{links:?}"
    );

    // Workspace symbols: the section of the open document and of the
    // workspace files.
    lsp_send(
        &mut stdin,
        &request(6, "workspace/symbol", serde_json::json!({"query": "scope"})),
    );
    let symbols = lsp_read(&mut reader);
    let names: Vec<&str> = symbols["result"]
        .as_array()
        .unwrap_or_else(|| panic!("symbols are an array: {symbols}"))
        .iter()
        .filter_map(|symbol| symbol["name"].as_str())
        .collect();
    assert!(names.contains(&"Scope"), "{symbols}");

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

// --- accessibility, localization, provenance and hardening (#150-#152) -------

fn rich_document() -> TempDocument {
    TempDocument::new(
        "a11y",
        "document {\n  output {\n    svg {\n      accessible: true\n    }\n  }\n}\n\n~~ Scope\n\
         type: iso-standard.section.scope\n\
         id: scope\n\
         locale: en\n\n\
         Rice is a grain.\n\n\
         {\ntype: figure\nid: fig-1\nalt: \"A bag of rice\"\n\n! grain.png\n}\n\n\
         {\ntype: table\nid: tab-1\nheader-rows: 1\ntitle: \"Measured values\"\n\n\
         | Sample | Moisture |\n| A | 14.2 % |\n}\n",
    )
}

#[test]
fn a11y_verb_checks_the_projections_and_prints_the_acr() {
    let document = rich_document();
    let path = document.path.to_str().unwrap();
    let html = run(&["a11y", path, "--target", "html"]);
    assert_eq!(html.status.code(), Some(0), "{}", stdout(&html));
    assert!(
        stdout(&html).contains("html WCAG 2.2 AA: pass"),
        "{}",
        stdout(&html)
    );

    let all = run(&["a11y", path, "--target", "all", "--format", "json"]);
    assert_eq!(all.status.code(), Some(0), "{}", stdout(&all));
    let report: serde_json::Value = serde_json::from_str(&stdout(&all)).expect("JSON report");
    assert_eq!(report["ok"], true, "{report}");
    let reports = report["reports"].as_array().expect("reports");
    assert_eq!(reports.len(), 4);
    for entry in reports {
        assert_eq!(entry["passed"], true, "{entry}");
        assert!(entry["checks"]
            .as_array()
            .is_some_and(|checks| !checks.is_empty()));
    }
    let pdf = reports
        .iter()
        .find(|entry| entry["target"] == "pdf")
        .expect("the pdf report");
    assert!(
        pdf["measured_gaps"]
            .as_array()
            .is_some_and(|gaps| !gaps.is_empty()),
        "{pdf}"
    );

    let acr = run(&["a11y", path, "--format", "acr"]);
    assert_eq!(acr.status.code(), Some(0), "{}", stdout(&acr));
    for needle in [
        "# Accessibility Conformance Report",
        "WCAG 2.2 Level AA",
        "1.1.1",
        "PDF/UA-2",
        "Measured gaps",
    ] {
        assert!(stdout(&acr).contains(needle), "the ACR misses {needle}");
    }

    let unknown = run(&["a11y", path, "--target", "nope"]);
    assert_eq!(unknown.status.code(), Some(2));
}

#[test]
fn l10n_verb_round_trips_xliff_and_prints_mf2_and_the_guide() {
    let document = TempDocument::new(
        "l10n",
        "locale: \"en\"\n\n~~\n\
         type: iso-standard.section.scope\n\
         id: scope\n\
         title: { en: \"Scope\", fr: \"Domaine d'application\" }\n\n\
         Body.\n",
    );
    let path = document.path.to_str().unwrap();
    let exported = run(&["l10n", "xliff", path]);
    assert_eq!(exported.status.code(), Some(0), "{}", stderr(&exported));
    let xliff = stdout(&exported);
    assert!(xliff.contains("version=\"2.2\""), "{xliff}");
    assert!(
        xliff.contains("urn:oasis:names:tc:xliff:document:2.2"),
        "{xliff}"
    );
    assert!(xliff.contains("<segment id=\""), "{xliff}");
    assert!(xliff.contains("Domaine d&apos;application"), "{xliff}");
    let xliff_path = document.directory.join("out.xliff");
    fs::write(&xliff_path, &xliff).expect("the xliff writes");

    let imported = run(&["l10n", "import", path, xliff_path.to_str().unwrap()]);
    assert_eq!(imported.status.code(), Some(0), "{}", stdout(&imported));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&imported)).expect("the import report is JSON");
    assert_eq!(report["ok"], true, "{report}");
    assert!(report["applied"]
        .as_u64()
        .is_some_and(|applied| applied > 0));
    assert_eq!(report["unresolved"], serde_json::json!([]));

    // Editing a target and importing applies the translation.
    let edited_xliff = xliff.replace(
        "<target state=\"initial\">Domaine d&apos;application</target>",
        "<target state=\"initial\">Champ d&apos;application</target>",
    );
    let edited_path = document.directory.join("edited.xliff");
    fs::write(&edited_path, edited_xliff).expect("the edited xliff writes");
    let graph_path = document.directory.join("graph.json");
    let imported = run(&[
        "l10n",
        "import",
        path,
        edited_path.to_str().unwrap(),
        "--out",
        graph_path.to_str().unwrap(),
    ]);
    assert_eq!(imported.status.code(), Some(0), "{}", stdout(&imported));
    let graph = fs::read_to_string(&graph_path).expect("the graph writes");
    assert!(graph.contains("Champ d'application"), "{graph}");

    let mf2 = run(&["l10n", "mf2", path, "--locale", "fr"]);
    assert_eq!(mf2.status.code(), Some(0));
    assert!(stdout(&mf2).contains("# Selagraph MF2 bundle — locale fr"));
    assert!(stdout(&mf2).contains("Domaine d'application"));
    let diagnostics = run(&["l10n", "mf2", path, "--locale", "fr", "--diagnostics"]);
    assert!(
        stdout(&diagnostics).contains("{$detail}"),
        "{}",
        stdout(&diagnostics)
    );
    let guide = run(&["l10n", "guide"]);
    assert_eq!(guide.status.code(), Some(0));
    assert!(stdout(&guide).contains("# Selagraph localization guide"));
    assert!(stdout(&guide).contains("XLIFF 2.2"));
}

#[test]
fn provenance_create_and_verify_detect_tampering() {
    let document = rich_document();
    let key = selagraph::security::generate_signing_key().expect("a key pair is generated");
    let private_key_path = document.directory.join("private.pem");
    let public_key_path = document.directory.join("public.pem");
    fs::write(&private_key_path, &key.private_key).expect("the private key writes");
    fs::write(&public_key_path, &key.public_key).expect("the public key writes");
    let projection_path = document.directory.join("out.html");
    let manifest_path = document.directory.join("manifest.json");
    let created = run(&[
        "provenance",
        "create",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--out",
        projection_path.to_str().unwrap(),
        "--manifest",
        manifest_path.to_str().unwrap(),
        "--sign-key",
        private_key_path.to_str().unwrap(),
        "--timestamp",
        "2027-01-01T12:00:00Z",
        "--ai-used",
        "--ai-model",
        "example-model",
        "--ai-purpose",
        "drafting",
        "--human-reviewed",
    ]);
    assert_eq!(created.status.code(), Some(0), "{}", stderr(&created));
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("the manifest writes"))
            .expect("the manifest is JSON");
    assert_eq!(manifest["kind"], "selagraph.provenance.manifest");
    assert_eq!(manifest["generated"]["timestamp"], "2027-01-01T12:00:00Z");
    assert_eq!(manifest["ai_disclosure"]["used"], true);
    assert_eq!(manifest["ai_disclosure"]["models"][0], "example-model");
    assert_eq!(manifest["signature"]["algorithm"], "ml-dsa");

    let verified = run(&[
        "provenance",
        "verify",
        manifest_path.to_str().unwrap(),
        "--projection",
        projection_path.to_str().unwrap(),
        "--document",
        document.path.to_str().unwrap(),
        "--public-key",
        public_key_path.to_str().unwrap(),
    ]);
    assert_eq!(verified.status.code(), Some(0), "{}", stdout(&verified));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&verified)).expect("the verify report is JSON");
    assert_eq!(report["valid"], true, "{report}");
    assert_eq!(report["signature_verified"], true, "{report}");

    // Tamper with the projection: verification fails on the hash.
    fs::write(
        &projection_path,
        format!(
            "{}<!-- injected -->",
            fs::read_to_string(&projection_path).unwrap()
        ),
    )
    .expect("the projection is tampered");
    let tampered = run(&[
        "provenance",
        "verify",
        manifest_path.to_str().unwrap(),
        "--projection",
        projection_path.to_str().unwrap(),
        "--public-key",
        public_key_path.to_str().unwrap(),
    ]);
    assert_eq!(tampered.status.code(), Some(1));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&tampered)).expect("the report is JSON");
    assert_eq!(report["valid"], false, "{report}");
    assert!(report["checks"].as_array().is_some_and(|checks| checks
        .iter()
        .any(|check| check["name"] == "projection_hash" && check["ok"] == false)));

    // Recreate the projection, then tamper with a signed field of the manifest.
    let recreated = run(&[
        "provenance",
        "create",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--out",
        projection_path.to_str().unwrap(),
        "--manifest",
        manifest_path.to_str().unwrap(),
        "--sign-key",
        private_key_path.to_str().unwrap(),
        "--timestamp",
        "2027-01-01T12:00:00Z",
    ]);
    assert_eq!(recreated.status.code(), Some(0), "{}", stderr(&recreated));
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["generated"]["timestamp"] = serde_json::json!("2030-01-01T00:00:00Z");
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let tampered = run(&[
        "provenance",
        "verify",
        manifest_path.to_str().unwrap(),
        "--public-key",
        public_key_path.to_str().unwrap(),
    ]);
    assert_eq!(tampered.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout(&tampered)).unwrap();
    assert_eq!(report["signature_verified"], false, "{report}");

    // The project verb can emit a manifest beside the projection.
    let manifest2 = document.directory.join("manifest2.json");
    let projected = run(&[
        "project",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--provenance",
        manifest2.to_str().unwrap(),
        "--sign-key",
        private_key_path.to_str().unwrap(),
    ]);
    assert_eq!(projected.status.code(), Some(0), "{}", stderr(&projected));
    let projection2 = document.directory.join("out2.html");
    fs::write(&projection2, &projected.stdout).unwrap();
    let verified = run(&[
        "provenance",
        "verify",
        manifest2.to_str().unwrap(),
        "--projection",
        projection2.to_str().unwrap(),
        "--public-key",
        public_key_path.to_str().unwrap(),
    ]);
    assert_eq!(verified.status.code(), Some(0), "{}", stdout(&verified));
}

#[test]
fn root_confinement_is_enforced_on_the_cli_mcp_and_lsp() {
    use std::process::Stdio;
    let root = TempDir::new("confine-root");
    let inside = root.path.join("inside.sel");
    fs::write(&inside, "~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
    let escape = root.path.join("escape.sel");
    fs::write(&escape, "include \"../outside.sel\"\n").unwrap();
    let outside_dir = TempDir::new("confine-outside");
    let outside = outside_dir.path.join("outside.sel");
    fs::write(&outside, "~~ Outside\ntype: iso-standard.section.scope\n").unwrap();

    // CLI: inside passes, outside and an escaping include are refused.
    let ok = run(&[
        "--root",
        root.path.to_str().unwrap(),
        "check",
        inside.to_str().unwrap(),
    ]);
    assert_eq!(ok.status.code(), Some(0), "{}", stdout(&ok));
    let denied = run(&[
        "--root",
        root.path.to_str().unwrap(),
        "check",
        outside.to_str().unwrap(),
    ]);
    assert_eq!(denied.status.code(), Some(1));
    assert!(
        stdout(&denied).contains("SG-Confine-001")
            || stderr(&denied).contains("outside the allowed roots"),
        "{}{}",
        stdout(&denied),
        stderr(&denied)
    );
    let escaped = run(&[
        "--root",
        root.path.to_str().unwrap(),
        "check",
        escape.to_str().unwrap(),
    ]);
    assert_eq!(escaped.status.code(), Some(1), "{}", stdout(&escaped));
    assert!(
        stdout(&escaped).contains("SG-Confine-001")
            || stderr(&escaped).contains("outside the allowed roots"),
        "{}{}",
        stdout(&escaped),
        stderr(&escaped)
    );

    // MCP: the same confinement and the JSON-lines audit log.
    let audit = root.path.join("mcp-audit.jsonl");
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args([
            "mcp",
            "--root",
            root.path.to_str().unwrap(),
            "--audit-log",
            audit.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the MCP server starts");
    let mut stdin = child.stdin.take().expect("the MCP stdin");
    let stdout = child.stdout.take().expect("the MCP stdout");
    let mut reader = std::io::BufReader::new(stdout);
    for (id, path) in [(1, &outside), (2, &inside)] {
        mcp_send(
            &mut stdin,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": {"name": "selagraph_parse", "arguments": {"file": path.to_str().unwrap()}}
            }),
        );
        let response = mcp_read(&mut reader);
        let result = mcp_tool_text(&response);
        if id == 1 {
            assert_eq!(result["ok"], false, "{result}");
            assert!(result["error"]
                .as_str()
                .is_some_and(|message| message.contains("outside the allowed roots")));
        } else {
            assert_eq!(result["ok"], true, "{result}");
        }
    }
    mcp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    );
    drop(stdin);
    let status = child.wait().expect("the MCP server exits");
    assert_eq!(status.code(), Some(0));
    let audit_text = fs::read_to_string(&audit).expect("the MCP audit log writes");
    let records: Vec<serde_json::Value> = audit_text
        .lines()
        .map(|line| serde_json::from_str(line).expect("each audit line is JSON"))
        .collect();
    assert!(
        records.iter().any(|record| {
            record["server"] == "mcp"
                && record["event"] == "tool_call"
                && record["tool"] == "selagraph_parse"
                && record["policy"]["decision"] == "denied"
                && record["ok"] == false
        }),
        "{records:?}"
    );
    assert!(
        records.iter().any(|record| {
            record["server"] == "mcp"
                && record["event"] == "tool_call"
                && record["policy"]["decision"] == "allowed"
                && record["ok"] == true
        }),
        "{records:?}"
    );

    // LSP: a denied URI gets SG-Confine-001 and an audit record.
    let lsp_audit = root.path.join("lsp-audit.jsonl");
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args([
            "lsp",
            "--root",
            root.path.to_str().unwrap(),
            "--audit-log",
            lsp_audit.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the LSP stdin");
    let stdout = child.stdout.take().expect("the LSP stdout");
    let mut reader = std::io::BufReader::new(stdout);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let initialized = lsp_read(&mut reader);
    assert_eq!(initialized["id"], 1, "{initialized}");
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": format!("file://{}", outside.display()),
                "languageId": "selagraph",
                "version": 1,
                "text": "~~ Outside\ntype: iso-standard.section.scope\n"
            }}
        }),
    );
    let denied = lsp_read(&mut reader);
    assert_eq!(
        denied["method"], "textDocument/publishDiagnostics",
        "{denied}"
    );
    assert_eq!(
        denied["params"]["diagnostics"][0]["code"], "SG-Confine-001",
        "{denied}"
    );
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": format!("file://{}", inside.display()),
                "languageId": "selagraph",
                "version": 1,
                "text": "~~ Scope\ntype: iso-standard.section.scope\n"
            }}
        }),
    );
    let allowed = lsp_read(&mut reader);
    assert_eq!(
        allowed["method"], "textDocument/publishDiagnostics",
        "{allowed}"
    );
    assert!(
        allowed["params"]["diagnostics"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "{allowed}"
    );
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the language server exits");
    assert_eq!(status.code(), Some(0));
    let lsp_audit_text = fs::read_to_string(&lsp_audit).expect("the LSP audit log writes");
    let records: Vec<serde_json::Value> = lsp_audit_text
        .lines()
        .map(|line| serde_json::from_str(line).expect("each audit line is JSON"))
        .collect();
    assert!(
        records.iter().any(|record| {
            record["server"] == "lsp"
                && record["method"] == "textDocument/didOpen"
                && record["policy"]["decision"] == "denied"
        }),
        "{records:?}"
    );
    assert!(
        records.iter().any(|record| {
            record["server"] == "lsp"
                && record["method"] == "textDocument/didOpen"
                && record["policy"]["decision"] == "allowed"
        }),
        "{records:?}"
    );
    assert!(
        records.iter().any(|record| {
            record["server"] == "lsp"
                && record["event"] == "policy"
                && record["decision"] == "denied"
        }),
        "{records:?}"
    );
}

// --- model registry: remote/default lookup, cache and verification -----------

mod registry_http {
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;

    pub struct TestServer {
        pub base: String,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl TestServer {
        pub fn start(routes: BTreeMap<String, Vec<u8>>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("the test server binds");
            let address = listener.local_addr().expect("the test server address");
            listener
                .set_nonblocking(true)
                .expect("the test server is non-blocking");
            let routes = Arc::new(Mutex::new(routes));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_routes = Arc::clone(&routes);
            let thread_stop = Arc::clone(&stop);
            let handle = std::thread::spawn(move || loop {
                if thread_stop.load(Ordering::SeqCst) {
                    return;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buffer = [0u8; 4096];
                        let read = stream.read(&mut buffer).unwrap_or(0);
                        let request = String::from_utf8_lossy(&buffer[..read]);
                        let path = request
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/")
                            .to_string();
                        let body = thread_routes.lock().unwrap().get(&path).cloned();
                        let response = match body {
                            Some(body) => {
                                let mut out = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                )
                                .into_bytes();
                                out.extend_from_slice(&body);
                                out
                            }
                            None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                        };
                        let _ = stream.write_all(&response);
                        let _ = stream.flush();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => return,
                }
            });
            Self {
                base: format!("http://{address}"),
                stop,
                handle: Some(handle),
            }
        }

        pub fn stop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

fn run_clean(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_selagraph"));
    command
        .args(args)
        .env_remove("SELAGRAPH_REGISTRY")
        .env_remove("SELAGRAPH_REGISTRY_URL")
        .env_remove("SELAGRAPH_REGISTRY_CACHE")
        .env_remove("SELAGRAPH_OFFLINE");
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("the selagraph binary runs")
}

const REGISTRY_MODEL: &str = "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n";

#[test]
fn registry_remote_lookup_cache_verify_and_offline_fallback() {
    let root = TempDocument::new(
        "registry-remote",
        "use m@1\n\n~~ Scope\ntype: m.sample\nmass: 2.5 µg\n",
    );
    let base_dir = root.directory.clone();
    let cache = base_dir.join("cache");
    let model = format!("{REGISTRY_MODEL}// 1.0.0\n");
    let checksum = selagraph::registry::checksum_of(model.as_bytes());
    let index = format!(
        "registry: test\nmodels:\n- module: m\n  version: \"1.0.0\"\n  checksum: {checksum}\n  path: registry/m/1.0.0/model.selm\n"
    );
    let mut routes = std::collections::BTreeMap::new();
    routes.insert("/index.yaml".to_string(), index.into_bytes());
    routes.insert("/m/1.0.0/model.selm".to_string(), model.into_bytes());
    let mut server = registry_http::TestServer::start(routes);
    let base = server.base.clone();
    let cache_text = cache.display().to_string();
    let base_text = base_dir.display().to_string();

    let resolve = run_clean(
        &[
            "registry",
            "resolve",
            "m@1",
            "--base",
            &base_text,
            "--registry-url",
            &base,
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    assert_eq!(resolve.status.code(), Some(0), "{}", stderr(&resolve));
    let resolved: serde_json::Value = serde_json::from_str(stdout(&resolve).trim()).unwrap();
    assert_eq!(resolved["ok"], true, "{resolved}");
    assert_eq!(resolved["module"], "m", "{resolved}");
    assert_eq!(resolved["version"], "1.0.0", "{resolved}");
    assert_eq!(resolved["source"], "remote", "{resolved}");
    assert_eq!(resolved["transparency"], "absent", "{resolved}");
    assert_eq!(resolved["checksum"], checksum.as_str(), "{resolved}");
    assert_eq!(resolved["cached"], false, "{resolved}");
    let cached_path = cache
        .join("sha3-256")
        .join(checksum.trim_start_matches("sha3-256:"));
    assert!(cached_path.is_file(), "the verified model is cached");

    // `lock` with the remote registry records the URL location and checksum.
    let lock = run_clean(
        &[
            "lock",
            root.path.to_str().unwrap(),
            "--registry-url",
            &base,
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    assert_eq!(lock.status.code(), Some(0), "{}", stderr(&lock));
    let lock_text = fs::read_to_string(base_dir.join("selagraph.lock")).unwrap();
    assert!(
        lock_text.contains(&format!("location: {base}/m/1.0.0/model.selm")),
        "{lock_text}"
    );
    assert!(
        lock_text.contains(&format!("checksum: {checksum}")),
        "{lock_text}"
    );

    // Verification of the remote registry index and model.
    let verify = run_clean(
        &[
            "registry",
            "verify",
            "m@1",
            "--registry-url",
            &base,
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    assert_eq!(verify.status.code(), Some(0), "{}", stderr(&verify));
    let verified: serde_json::Value = serde_json::from_str(stdout(&verify).trim()).unwrap();
    assert_eq!(verified["ok"], true, "{verified}");
    assert_eq!(verified["verification"]["entries"], 1, "{verified}");
    assert_eq!(
        verified["verification"]["checksum"],
        checksum.as_str(),
        "{verified}"
    );

    // Cache inspection and configuration info.
    let cache_report = run_clean(&["registry", "cache", "--registry-cache", &cache_text], &[]);
    assert_eq!(
        cache_report.status.code(),
        Some(0),
        "{}",
        stderr(&cache_report)
    );
    let cache_json: serde_json::Value = serde_json::from_str(stdout(&cache_report).trim()).unwrap();
    assert_eq!(cache_json["ok"], true, "{cache_json}");
    assert_eq!(cache_json["cache"]["entries"].as_array().unwrap().len(), 1);
    let info = run_clean(
        &[
            "registry",
            "info",
            "--registry-url",
            &base,
            "--offline",
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    let info_json: serde_json::Value = serde_json::from_str(stdout(&info).trim()).unwrap();
    assert_eq!(info_json["config"]["url"], base.as_str(), "{info_json}");
    assert_eq!(info_json["config"]["offline"], true, "{info_json}");

    // The server stops: the lockfile pin resolves offline from the cache.
    server.stop();
    let offline = run_clean(
        &[
            "check",
            root.path.to_str().unwrap(),
            "--offline",
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    assert_eq!(
        offline.status.code(),
        Some(0),
        "{}{}",
        stdout(&offline),
        stderr(&offline)
    );

    // Even without `--offline`, a network failure falls back to the cache.
    let fallback = run_clean(
        &[
            "check",
            root.path.to_str().unwrap(),
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    assert_eq!(
        fallback.status.code(),
        Some(0),
        "{}{}",
        stdout(&fallback),
        stderr(&fallback)
    );

    // A corrupt cached model fails closed with SG-Model-002.
    fs::write(&cached_path, b"corrupt").unwrap();
    let corrupt = run_clean(
        &[
            "check",
            root.path.to_str().unwrap(),
            "--offline",
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    assert_eq!(corrupt.status.code(), Some(1));
    assert!(
        stdout(&corrupt).contains("SG-Model-002") || stderr(&corrupt).contains("SG-Model-002"),
        "{}{}",
        stdout(&corrupt),
        stderr(&corrupt)
    );
}

#[test]
fn registry_local_directory_takes_precedence_over_the_remote_url() {
    let root = TempDocument::new(
        "registry-precedence",
        "use m@1\n\n~~ Scope\ntype: m.sample\nmass: 2.5 µg\n",
    );
    let base_dir = root.directory.clone();
    let local = base_dir.join("local-registry");
    fs::create_dir_all(local.join("m/1.1.0")).unwrap();
    let local_model = format!("{REGISTRY_MODEL}// local 1.1.0\n");
    fs::write(local.join("m/1.1.0/model.selm"), &local_model).unwrap();
    let local_checksum = selagraph::registry::checksum_of(local_model.as_bytes());

    let remote_model = format!("{REGISTRY_MODEL}// remote 1.0.0\n");
    let remote_checksum = selagraph::registry::checksum_of(remote_model.as_bytes());
    let index = format!(
        "registry: test\nmodels:\n- module: m\n  version: \"1.0.0\"\n  checksum: {remote_checksum}\n  path: registry/m/1.0.0/model.selm\n"
    );
    let mut routes = std::collections::BTreeMap::new();
    routes.insert("/index.yaml".to_string(), index.into_bytes());
    routes.insert("/m/1.0.0/model.selm".to_string(), remote_model.into_bytes());
    let server = registry_http::TestServer::start(routes);
    let cache = base_dir.join("cache");
    let cache_text = cache.display().to_string();
    let local_text = local.display().to_string();
    let base_text = base_dir.display().to_string();

    let resolve = run_clean(
        &[
            "registry",
            "resolve",
            "m@1",
            "--base",
            &base_text,
            "--registry",
            &local_text,
            "--registry-url",
            &server.base,
            "--registry-cache",
            &cache_text,
        ],
        &[],
    );
    assert_eq!(resolve.status.code(), Some(0), "{}", stderr(&resolve));
    let resolved: serde_json::Value = serde_json::from_str(stdout(&resolve).trim()).unwrap();
    assert_eq!(resolved["source"], "local-registry", "{resolved}");
    assert_eq!(resolved["version"], "1.1.0", "{resolved}");
    assert_eq!(resolved["checksum"], local_checksum.as_str(), "{resolved}");

    // The environment variable is the fallback when no --registry is given.
    let via_env = run_clean(
        &[
            "registry",
            "resolve",
            "m@1",
            "--base",
            &base_text,
            "--registry-url",
            &server.base,
            "--registry-cache",
            &cache_text,
        ],
        &[("SELAGRAPH_REGISTRY", &local_text)],
    );
    let resolved_env: serde_json::Value = serde_json::from_str(stdout(&via_env).trim()).unwrap();
    assert_eq!(resolved_env["source"], "local-registry", "{resolved_env}");
    assert_eq!(resolved_env["version"], "1.1.0", "{resolved_env}");

    // `--offline` with no cache and no local registry reports a clear
    // diagnostic for an explicit URL.
    let offline = run_clean(
        &[
            "registry",
            "resolve",
            "m@1",
            "--base",
            &base_text,
            "--registry-url",
            &server.base,
            "--registry-cache",
            &cache_text,
            "--offline",
        ],
        &[],
    );
    assert_eq!(offline.status.code(), Some(1));
    let failed: serde_json::Value = serde_json::from_str(stdout(&offline).trim()).unwrap();
    assert_eq!(failed["ok"], false, "{failed}");
    assert_eq!(failed["diagnostics"][0]["code"], "SG-IO-002", "{failed}");
    assert!(
        failed["diagnostics"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("offline"),
        "{failed}"
    );
}

#[test]
fn registry_usage_errors_exit_two() {
    let output = run_clean(&["registry"], &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("usage: selagraph registry"));
    let output = run_clean(&["registry", "resolve"], &[]);
    assert_eq!(output.status.code(), Some(2));
    let output = run_clean(&["registry", "bogus"], &[]);
    assert_eq!(output.status.code(), Some(2));
}
