use ofs_to_ghaw::{compiler, ofs};
use std::fs;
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

const FACTORY: &str = "schemaVersion: \"0.2.0\"\nname: f\nrepositories: [{owner: a, name: b}]\n";
const ENABLED: &str = "x-gh-aw: {enabled: true}\n";
const FOREMAN: &str = "---\nworkerRole: foreman\n---\n";

/// Writes a factory to a temporary directory and compiles it.
fn compile_files(files: &[(&str, &str)]) -> anyhow::Result<(ofs::FactoryBundle, compiler::CompileResult)> {
    let tmp = tempfile::tempdir()?;
    for (rel, content) in files {
        let path = tmp.path().join(rel);
        fs::create_dir_all(path.parent().expect("parent"))?;
        fs::write(path, content)?;
    }
    let bundle = ofs::load(tmp.path())?;
    let opts = compiler::Options {
        include_scorers: true,
        ..Default::default()
    };
    let res = compiler::compile(&bundle, &opts)?;
    Ok((bundle, res))
}

fn frontmatter(res: &compiler::CompileResult, name: &str) -> serde_yaml::Value {
    let file = res.files.iter().find(|f| f.rel_path == name).expect(name);
    let (fm, _) = ofs::parse_frontmatter(&file.content).expect("frontmatter");
    serde_yaml::from_str(fm.expect("frontmatter")).expect("yaml")
}

/// Compiles one automation with the given frontmatter.
fn compile_automation(fm: &str) -> (serde_yaml::Value, Vec<String>) {
    let automation = format!("---\n{fm}\n---\ndo\n");
    let factory = format!("{FACTORY}{ENABLED}");
    let (_, res) = compile_files(&[
        ("factory.yaml", &factory),
        ("workers/f/worker.md", FOREMAN),
        ("automations/a/automation.md", &automation),
    ])
    .expect("compile");
    let diags = res.diagnostics.iter().map(ToString::to_string).collect();
    (frontmatter(&res, "a.md"), diags)
}

#[test]
fn trigger_filters_guard_each_trigger() {
    let (fm, diags) = compile_automation(
        "triggers: [{provider: github, event: issue_labeled, filter: {repos: [a/b], labels: {in: [x, it's]}}}]",
    );
    assert_eq!(
        fm["if"],
        "${{ github.repository == 'a/b' && (github.event.label.name == 'x' || github.event.label.name == 'it''s') }}"
    );
    assert!(diags.is_empty(), "{diags:?}");

    let (fm, _) = compile_automation(
        "triggers:\n- {provider: github, event: pull_request_labeled, filter: {labels: {in: [x]}}}\n- {provider: schedule, event: cron_fired, schedule: {cron: 0 6 * * *, timezone: Europe/Stockholm}}",
    );
    assert_eq!(
        fm["if"],
        "${{ (github.event_name == 'pull_request' && github.event.action == 'labeled' && github.event.pull_request.head.repo.full_name == github.repository && github.event.label.name == 'x') || (github.event_name == 'schedule') }}"
    );
    assert_eq!(fm["on"]["schedule"][0]["timezone"], "Europe/Stockholm");

    let (fm, _) = compile_automation(
        "triggers: [{provider: github, event: pull_request_labeled, filter: {labels: {in: [x, y]}}}]",
    );
    assert_eq!(fm["on"]["label_command"]["name"][1], "y");

    let (_, diags) = compile_automation(
        "triggers: [{provider: github, event: issue_labeled, filter: {author: x}}]",
    );
    assert!(diags.iter().any(|d| d.contains("\"author\" is not supported")), "{diags:?}");
}

#[test]
fn declared_access_replaces_inherited() {
    let factory = format!(
        "{FACTORY}secrets: [FACTORY]\nmcpServers: {{factory: {{url: https://f.example.com}}}}\nworkerDefaults: {{secrets: [DEFAULT], mcpServers: {{default: {{url: https://d.example.com}}}}}}\n"
    );
    let (b, _) = compile_files(&[
        ("factory.yaml", &factory),
        ("workers/inherit/worker.md", FOREMAN),
        ("workers/narrow/worker.md", "---\nsecrets: [NARROW]\nmcpServers: {narrow: {url: https://n.example.com}}\n---\n"),
        ("workers/none/worker.md", "---\nsecrets: []\nmcpServers: {}\n---\n"),
        ("workers/nulls/worker.md", "---\nsecrets: null\nmcpServers: null\n---\n"),
    ])
    .expect("compile");
    for (worker, secret, server) in [
        ("inherit", "DEFAULT", "default"),
        ("narrow", "NARROW", "narrow"),
        ("none", "", ""),
        ("nulls", "DEFAULT", "default"),
    ] {
        let eff = b.resolve_automation(&ofs::Automation {
            worker: Some(worker.into()),
            ..Default::default()
        });
        assert_eq!(eff.secrets.join(","), secret, "{worker} secrets");
        let servers: Vec<_> = eff.mcp_servers.into_keys().collect();
        assert_eq!(servers.join(","), server, "{worker} mcpServers");
    }
}

#[test]
fn harness_auth_sets_credential_variables() {
    let trigger = "triggers: [{provider: github, event: push}]\nharness: ";
    let secret = "auth: {source: secret, secretName: TEAM_KEY}";
    for (harness, vars) in [
        ("type: claude-code", &["ANTHROPIC_API_KEY"][..]),
        ("type: codex", &["CODEX_API_KEY", "OPENAI_API_KEY"]),
        ("type: gemini", &["GEMINI_API_KEY"]),
        ("type: copilot", &["COPILOT_GITHUB_TOKEN"]),
        ("type: pi, model: anthropic/claude-sonnet-4-5", &["ANTHROPIC_API_KEY"]),
        ("type: pi, model: fireworks/glm", &["CODEX_API_KEY", "OPENAI_API_KEY"]),
    ] {
        let (fm, diags) = compile_automation(&format!("{trigger}{{{harness}, {secret}}}"));
        for var in vars {
            assert_eq!(fm["engine"]["env"][*var], "${{ secrets.TEAM_KEY }}", "{harness}");
        }
        assert!(fm["engine"].get("auth").is_none(), "{harness}");
        assert!(diags.is_empty(), "{harness}: {diags:?}");
    }
    let (_, diags) = compile_automation(&format!("{trigger}{{type: pi, model: other/x, {secret}}}"));
    assert!(diags.iter().any(|d| d.contains("not applied")), "{diags:?}");

    let factory = format!("{FACTORY}{ENABLED}workerDefaults: {{harness: {{type: claude-code, {secret}}}}}\n");
    for (worker, inherits) in [("harness: {model: m}", true), ("harness: {model: m, auth: null}", false)] {
        let worker = format!("---\nworkerRole: foreman\n{worker}\n---\n");
        let (_, res) = compile_files(&[
            ("factory.yaml", &factory),
            ("workers/f/worker.md", &worker),
            ("automations/a/automation.md", "---\ntriggers: [{provider: github, event: push}]\n---\n"),
        ])
        .expect("compile");
        assert_eq!(frontmatter(&res, "a.md")["engine"].get("env").is_some(), inherits);
    }
}

#[test]
fn extension_keys_pass_through() {
    let factory = format!(
        "{FACTORY}networkPolicy: {{deniedHosts: [bad.example.com]}}\nx-gh-aw: {{enabled: true, some-future-key: kept, steps: [{{run: extra}}], on: {{reaction: eyes}}, permissions: {{actions: read}}, fork-guard: false, protected-files: [go.mod]}}\n"
    );
    let (_, res) = compile_files(&[
        ("factory.yaml", &factory),
        ("workers/f/worker.md", "---\nworkerRole: foreman\nrunner: l\nrequiredRepos: [{owner: o, name: r}]\n---\n"),
        ("runners/l.yaml", "platform: {os: linux, arch: aarch64, linux: {dockerImage: x}}\ninstanceShape: {vcpus: 4, memoryGb: 8}\nsetupCommands: [setup]\n"),
        ("automations/a/automation.md", "---\ntriggers: [{provider: github, event: push}]\nx-gh-aw: {name: Custom}\n---\n"),
        ("scorers/s/scorer.md", "---\nname: s\n---\n"),
    ])
    .expect("compile");
    let fm = frontmatter(&res, "a.md");
    assert_eq!(fm["some-future-key"], "kept");
    assert_eq!(fm["steps"][0]["run"], "setup");
    assert_eq!(fm["steps"][1]["run"], "extra");
    assert_eq!(fm["on"]["reaction"], "eyes");
    assert!(fm["on"].get("push").is_some());
    assert_eq!(fm["permissions"]["actions"], "read");
    assert_eq!(fm["permissions"]["contents"], "read");
    assert_eq!(fm["network"]["blocked"][0], "bad.example.com");
    assert!(fm.get("fork-guard").is_none() && fm.get("protected-files").is_none());

    let scorer = frontmatter(&res, "scorer-s.md");
    assert_eq!(scorer["some-future-key"], "kept");
    assert_eq!(scorer["on"]["workflow_run"]["workflows"][0], "Custom");

    let diags: String = res.diagnostics.iter().map(|d| format!("{d}\n")).collect();
    for want in ["o/r", "platform.arch", "instanceShape"] {
        assert!(diags.contains(want), "no diagnostic mentions {want}:\n{diags}");
    }
}

#[test]
fn unsupported_or_invalid_settings_fail() {
    for (extra, want) in [
        ("extends: ../base\n", "extends"),
        ("x-gh-aw: {enabled: \"true\"}\n", "enabled"),
        ("x-gh-aw: {enabled: true, fork-guard: \"false\"}\n", "fork-guard"),
        ("x-gh-aw: {enabled: true, protected-files: go.mod}\n", "protected-files"),
        ("x-gh-aw: {enabled: true}\nworkerDefaults: {runner: mac}\n", "macos"),
        ("x-gh-aw: {enabled: true}\nworkerDefaults: {runner: win}\n", "windows"),
    ] {
        let factory = format!("{FACTORY}{extra}");
        let err = compile_files(&[
            ("factory.yaml", &factory),
            ("runners/mac.yaml", "platform: {os: macos}\n"),
            ("runners/win.yaml", "platform: {os: windows}\n"),
            ("automations/a/automation.md", "---\ntriggers: []\n---\n"),
        ])
        .expect_err(want);
        assert!(format!("{err:#}").contains(want), "{err:#}");
    }
}

#[test]
fn model_and_harness_replace_each_other() {
    let codex = "harness: {type: codex, model: gpt-base}";
    for (defaults, worker, engine, model) in [
        (codex, "model: claude-w", "claude", "claude-w"),
        ("model: claude-d", codex, "codex", "gpt-base"),
        (codex, "harness: {model: gpt-w}", "codex", "gpt-w"),
        (codex, "description: d", "codex", "gpt-base"),
    ] {
        let factory = format!("{FACTORY}{ENABLED}workerDefaults: {{{defaults}}}\n");
        let worker = format!("---\nworkerRole: foreman\n{worker}\n---\n");
        let (_, res) = compile_files(&[
            ("factory.yaml", &factory),
            ("workers/f/worker.md", &worker),
            ("automations/a/automation.md", "---\ntriggers: [{provider: github, event: push}]\n---\n"),
        ])
        .expect("compile");
        let fm = frontmatter(&res, "a.md");
        assert_eq!(fm["engine"]["id"], engine, "{defaults} / {worker}");
        assert_eq!(fm["engine"]["model"], model, "{defaults} / {worker}");
    }
    let (_, diags) = compile_automation("triggers: [{provider: github, event: push}]\nmodel: mystery-1");
    assert!(diags.iter().any(|d| d.contains("mystery-1")), "{diags:?}");
}

#[test]
fn scorer_applies_execution_settings() {
    let factory = format!(
        "{FACTORY}{ENABLED}mcpServers: {{factory: {{url: https://f.example.com}}}}\nnetworkPolicy: {{allowedHosts: [ok.example.com], deniedHosts: [bad.example.com]}}\n"
    );
    let (_, res) = compile_files(&[
        ("factory.yaml", &factory),
        ("runners/l.yaml", "setupCommands: [setup]\nx-gh-aw: {runs-on: ubuntu-24.04-arm}\n"),
        ("scorers/s/scorer.md", "---\nname: s\nrunner: l\nmcpServers: {own: {url: https://own.example.com}}\n---\n"),
    ])
    .expect("compile");
    let fm = frontmatter(&res, "scorer-s.md");
    assert_eq!(fm["mcp-servers"]["own"]["url"], "https://own.example.com");
    assert!(fm["mcp-servers"].get("factory").is_none());
    assert_eq!(fm["network"]["allowed"][1], "ok.example.com");
    assert_eq!(fm["network"]["allowed"][2], "own.example.com");
    assert_eq!(fm["network"]["blocked"][0], "bad.example.com");
    assert_eq!(fm["steps"][0]["run"], "setup");
    assert_eq!(fm["runs-on"], "ubuntu-24.04-arm");
}

#[test]
fn only_enabled_automations_are_generated() {
    let on = "x-gh-aw: {enabled: true}";
    let off = "x-gh-aw: {enabled: false}";
    for (factory, automation, want) in [
        ("", on, None),
        (on, "", None),
        (on, off, Some("x-gh-aw.enabled is false")),
        ("x-gh-aw: {max-turns: 3}", "", Some("Set x-gh-aw.enabled: true")),
        ("", "x-target: warp", Some("x-target: warp")),
        (on, "x-target: warp\nx-gh-aw: {enabled: false}", Some("x-target: warp")),
        (on, "enabled: false", Some("enabled is false")),
    ] {
        let factory = format!("{FACTORY}{factory}\n");
        let automation = format!("---\ntriggers: [{{provider: github, event: push}}]\n{automation}\n---\n");
        let (_, res) = compile_files(&[
            ("factory.yaml", &factory),
            ("workers/f/worker.md", FOREMAN),
            ("automations/a/automation.md", &automation),
            ("scorers/s/scorer.md", "---\nname: s\nx-target: warp\nx-gh-aw: {enabled: false}\n---\n"),
        ])
        .expect("compile");
        assert_eq!(res.files.len(), usize::from(want.is_none()), "{automation}");
        assert_eq!(res.skipped.last().expect("scorer").source, "scorer s");
        if let Some(want) = want {
            assert!(res.skipped[0].reason.contains(want), "{:?}", res.skipped);
        }
    }
}
