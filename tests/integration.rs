use ofs_to_ghaw::{compiler, ofs};
use std::path::Path;
use std::process::Command;

#[test]
fn load_validate_and_compile_acme_factory() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/acme-factory");
    let bundle = ofs::load(&dir).expect("load acme-factory");
    let issues = ofs::validate(&bundle);
    assert!(
        !ofs::has_errors(&issues),
        "unexpected validation errors: {issues:?}"
    );
    assert_eq!(bundle.factory.name, "acme-engineering");

    // Verify OFS §4 worker skill override precedence.
    let autofix = bundle.automations.get("pr-autofix").expect("pr-autofix");
    let eff = bundle.resolve_automation(autofix);
    let sp = eff
        .skills
        .iter()
        .find(|s| s.name == "safe-patching")
        .expect("safe-patching skill");
    assert!(sp.body.contains("Respect PR author replies"));

    let res = compiler::compile(
        &bundle,
        &compiler::Options {
            default_engine: "claude".into(),
            fork_guard: true,
            include_scorers: true,
            prefix: String::new(),
        },
    )
    .expect("compile");
    assert_eq!(res.files.len(), 6);

    let find = |name: &str| {
        res.files
            .iter()
            .find(|f| f.rel_path == name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .content
            .clone()
    };

    let review = find("pr-review.md");
    assert!(review.contains("label_command:"));
    assert!(review.contains("name: ai-review"));
    assert!(review.contains("head.repo.full_name == github.repository"));

    let af = find("pr-autofix.md");
    assert!(af.contains("push-to-pull-request-branch:"));
    assert!(af.contains("Respect PR author replies"));

    let nightly = find("nightly-triage.md");
    assert!(nightly.contains("0 6 * * 1-5"));

    let wh = find("webhook-alert.md");
    assert!(wh.contains("repository_dispatch:"));
    assert!(wh.contains("webhook-pager"));

    let sc = find("scorer-pr-quality.md");
    assert!(sc.contains("workflow_run:"));
    assert!(sc.contains("0.80"));
}

#[test]
fn end_to_end_gh_aw_compile() {
    let has_gh_aw = Command::new("gh")
        .args(["aw", "version"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_gh_aw {
        return;
    }

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/acme-factory");
    let bundle = ofs::load(&dir).expect("load");
    let res = compiler::compile(
        &bundle,
        &compiler::Options {
            default_engine: "claude".into(),
            fork_guard: true,
            include_scorers: true,
            prefix: String::new(),
        },
    )
    .expect("compile");

    let tmp = tempfile::tempdir().expect("tempdir");
    let init = Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(tmp.path())
        .output()
        .expect("git init");
    assert!(init.status.success());

    let wf_dir = tmp.path().join(".github/workflows");
    compiler::write_files(&wf_dir, &res.files).expect("write_files");

    let ids: Vec<String> = res
        .files
        .iter()
        .map(|f| f.rel_path.trim_end_matches(".md").to_string())
        .collect();
    let out = Command::new("gh")
        .args(["aw", "compile"])
        .args(&ids)
        .current_dir(tmp.path())
        .output()
        .expect("gh aw compile");
    assert!(
        out.status.success(),
        "gh aw compile failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    for id in &ids {
        assert!(wf_dir.join(format!("{id}.lock.yml")).exists());
    }
}
