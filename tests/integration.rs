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
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/acme-factory");
    let bundle = ofs::load(&dir).expect("load");
    let opts = compiler::Options { include_scorers: true, ..Default::default() };
    gh_aw_compile(&compiler::compile(&bundle, &opts).expect("compile"));
}

#[test]
fn push_without_branch_filter_runs_on_every_ref() {
    let factory = format!("{FACTORY}{ENABLED}");
    let automation = |filter: &str| format!("---\ntriggers: [{{provider: github, event: push{filter}}}]\n---\ndo\n");
    let (_, res) = compile_files(&[
        ("factory.yaml", &factory),
        ("workers/f/worker.md", FOREMAN),
        ("automations/unfiltered/automation.md", &automation("")),
        ("automations/paths/automation.md", &automation(", filter: {paths: [src/**]}")),
        ("automations/branches/automation.md", &automation(", filter: {branches: [main]}")),
    ])
    .expect("compile");
    for (file, want) in [
        ("unfiltered.md", "{branches: ['**'], tags: ['**']}"),
        ("paths.md", "{branches: ['**'], tags: ['**'], paths: [src/**]}"),
        ("branches.md", "{branches: [main]}"),
    ] {
        let want: serde_yaml::Value = serde_yaml::from_str(want).expect("yaml");
        assert_eq!(frontmatter(&res, file)["on"]["push"], want, "{file}");
    }
    gh_aw_compile(&res);
}

/// `trigger_cases.yaml` is shared with ofs-to-ghaw.
#[test]
fn trigger_cases() {
    let cases: Vec<serde_yaml::Value> = serde_yaml::from_str(include_str!("trigger_cases.yaml")).expect("cases");
    let factory = format!("{FACTORY}{ENABLED}");
    let mut failures = Vec::new();
    let mut accepted = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().expect("name");
        let triggers = serde_yaml::to_string(&case["triggers"]).expect("triggers");
        let automation = format!("---\ntriggers:\n{triggers}---\ndo\n");
        let compiled = compile_files(&[
            ("factory.yaml", &factory),
            ("workers/f/worker.md", FOREMAN),
            ("automations/a/automation.md", &automation),
        ]);
        let res = match (compiled, case["error"].as_str()) {
            (Err(err), Some(want)) if format!("{err:#}").contains(want) => continue,
            (Ok((_, res)), None) => res,
            (other, _) => {
                let got = other.map(|(_, res)| frontmatter(&res, "a.md")["on"].clone());
                failures.push(format!("{name}: {got:?}"));
                continue;
            }
        };
        let fm = frontmatter(&res, "a.md");
        let warnings = res.diagnostics.iter().filter(|d| d.level == "warning").count() as u64;
        if fm["on"] != case["on"] || fm.get("if") != case.get("if") || warnings != case["warnings"].as_u64().unwrap_or(0) {
            failures.push(format!("{name}: on {:?} if {:?} warnings {warnings}", fm["on"], fm.get("if")));
        }
        accepted.extend(res.files.into_iter().map(|mut f| {
            f.rel_path = format!("{name}.md");
            f
        }));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    gh_aw_compile(&compiler::CompileResult { files: accepted, ..Default::default() });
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

#[test]
fn on_override_replaces_triggers_that_cannot_be_merged() {
    let triggers = "triggers: [{provider: github, event: push, filter: {branches: [main]}}, {provider: github, event: push, filter: {paths: [a/**]}}]";
    let factory = format!(
        "{FACTORY}{ENABLED}blueprint:\n  worker: f\n  start: {{to: plan}}\n  stages:\n    plan: {{worker: f, prompt: x, to: end}}\n"
    );
    for split in [false, true] {
        let automation = format!("---\nx-gh-aw: {{split-stages: {split}, on: {{push: {{branches: [dev]}}}}}}\n{triggers}\n---\ndo\n");
        let (_, res) = compile_files(&[
            ("factory.yaml", &factory),
            ("workers/f/worker.md", FOREMAN),
            ("automations/a/automation.md", &automation),
        ])
        .unwrap_or_else(|err| panic!("split-stages {split}: {err:#}"));
        let on = frontmatter(&res, "a.md")["on"].clone();
        let want: serde_yaml::Value = serde_yaml::from_str("push: {branches: [dev]}").expect("yaml");
        assert_eq!(on, want, "split-stages {split}");
    }
}

const PUSH: &str = "triggers: [{provider: github, event: push, filter: {branches: [main]}}]";

/// A factory with a foreman, planner and builder, and one automation for the foreman.
fn blueprint_files(factory: &str, automation: &str) -> Vec<(&'static str, String)> {
    vec![
        ("factory.yaml", format!("{FACTORY}{factory}")),
        ("stages/plan.md", "Write a plan.".into()),
        ("workers/foreman/worker.md", "---\nworkerRole: foreman\n---\nCoordinate.\n".into()),
        ("workers/planner/worker.md", "---\nworkerRole: triage\n---\nPlan carefully.\n".into()),
        ("workers/builder/worker.md", "---\nworkerRole: implement\n---\nBuild it.\n".into()),
        ("automations/all/automation.md", format!("---\n{PUSH}\n{automation}\n---\ndo\n")),
    ]
}

/// Compiles a factory and returns its files and messages. Validation errors fail it.
fn compile_valid(files: &[(&str, String)]) -> anyhow::Result<(compiler::CompileResult, String)> {
    let files: Vec<_> = files.iter().map(|(path, content)| (*path, content.as_str())).collect();
    let (bundle, res) = compile_files(&files)?;
    let issues = ofs::validate(&bundle);
    let mut messages: String = issues.iter().map(|i| format!("{i}\n")).collect();
    anyhow::ensure!(!ofs::has_errors(&issues), "{messages}");
    messages.extend(res.diagnostics.iter().map(|d| format!("{d}\n")));
    Ok((res, messages))
}

fn content<'a>(res: &'a compiler::CompileResult, name: &str) -> &'a str {
    &res.files.iter().find(|f| f.rel_path == name).unwrap_or_else(|| panic!("{name} not generated")).content
}

fn dispatch_targets(res: &compiler::CompileResult, name: &str) -> Vec<String> {
    let fm = frontmatter(res, name);
    serde_yaml::from_value(fm["safe-outputs"]["dispatch-workflow"]["workflows"].clone()).unwrap_or_default()
}

/// Checks that gh aw accepts the files, if it is installed.
fn gh_aw_compile(res: &compiler::CompileResult) {
    let run = |dir: &Path, program: &str, args: &[&str]| Command::new(program).args(args).current_dir(dir).output();
    let tmp = tempfile::tempdir().expect("tempdir");
    // Check once: gh may install the extension on first use, which parallel tests would race.
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !INSTALLED.get_or_init(|| run(tmp.path(), "gh", &["aw", "version"]).is_ok_and(|o| o.status.success())) {
        return;
    }
    run(tmp.path(), "git", &["init", "-q"]).expect("git init");
    compiler::write_files(&tmp.path().join(".github/workflows"), &res.files).expect("write");
    let out = run(tmp.path(), "gh", &["aw", "compile"]).expect("gh aw compile");
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    for id in res.files.iter().filter_map(|f| f.rel_path.strip_suffix(".md")) {
        assert!(tmp.path().join(format!(".github/workflows/{id}.lock.yml")).exists(), "{id} has no lock file");
    }
}

#[test]
fn blueprint_becomes_prompt_text() {
    let blueprint = "x-gh-aw: {enabled: true}
blueprint:
  worker: foreman
  start: {to: [{stage: plan, when: Large.}, {stage: build, when: Small.}]}
  stages:
    plan:
      worker: planner
      prompt: {file: stages/plan.md}
      gates: {signoff: {prompt: \"Safe?\", outputs: approved or revise}}
      to: [{stage: build, when: Approved.}, {stage: end, when: Nothing to do.}]
    build:
      start: {to: code}
      stages: {code: {worker: builder, prompt: Write the code., to: end}}
      to: end
";
    let (res, messages) = compile_valid(&blueprint_files(blueprint, "")).expect("compile");
    let all = content(&res, "all.md");
    for want in ["Write a plan.", "Expected answer: approved or revise", "Transition to `end`", "### Stage: code", "Start at `build` when Small."] {
        assert!(all.contains(want), "missing {want:?}:\n{all}");
    }
    assert!(messages.contains("plan/signoff") && messages.contains("code (builder), plan (planner)"), "{messages}");

    // A stage automation runs as the stage's worker and keeps the stage's gates.
    let (res, messages) = compile_valid(&blueprint_files(blueprint, "stage: plan")).expect("compile");
    let one = content(&res, "all.md");
    for want in ["Plan carefully.", "Human gate `signoff`", "Write a plan."] {
        assert!(one.contains(want), "missing {want:?}:\n{one}");
    }
    assert!(!messages.contains("planner"), "{messages}");

    // The blueprint belongs to its own worker.
    let (res, messages) = compile_valid(&blueprint_files(blueprint, "worker: builder")).expect("compile");
    assert!(!content(&res, "all.md").contains("Stage:") && messages.is_empty(), "{messages}");
}

/// all-build is allowed in x-gh-aw, but must not let the plan stage skip its gate.
const SPLIT: &str = "x-gh-aw: {enabled: true, split-stages: true, safe-outputs: {dispatch-workflow: [all-build]}}
blueprint:
  worker: foreman
  start: {to: plan}
  stages:
";
const GATED_STAGES: &str = "    plan:
      worker: planner
      prompt: Plan it.
      gates: {security: {prompt: \"Secure?\"}, signoff: {prompt: \"Safe?\"}}
      to: [{stage: build, when: Ready.}, {stage: plan, when: Unclear.}, {stage: end, when: Nothing to do.}]
    build: {worker: builder, prompt: Build it., to: review}
    review: {worker: planner, prompt: Review it., to: [{stage: build, when: Broken.}, {stage: end, when: Good.}]}
    unused: {prompt: x, to: end}
";

#[test]
fn split_stages_cannot_skip_a_gate() {
    let (res, messages) = compile_valid(&blueprint_files(&format!("{SPLIT}{GATED_STAGES}"), "")).expect("compile");
    for (file, target) in [
        ("all.md", "all-plan"),
        ("all-plan.md", "all-plan-gate"),
        ("all-build.md", "all-review"),
        ("all-review.md", "all-build"),
    ] {
        assert_eq!(dispatch_targets(&res, file), [target], "{file}");
    }
    assert_eq!(res.files.len(), 5);
    assert!(content(&res, "all-plan.md").contains("Plan carefully."));
    for want in ["gate-plan-security, gate-plan-signoff", "loop through build"] {
        assert!(messages.contains(want), "no message has {want:?}:\n{messages}");
    }

    let gate: serde_yaml::Value = serde_yaml::from_str(content(&res, "all-plan-gate.yml")).expect("yaml");
    assert_eq!(gate["jobs"]["gate-security"]["needs"], "check");
    assert_eq!(gate["jobs"]["gate-security"]["environment"], "gate-plan-security");
    assert_eq!(gate["jobs"]["gate-signoff"]["needs"], "gate-security");
    assert_eq!(gate["jobs"]["continue"]["needs"], "gate-signoff");
    gh_aw_compile(&res);
}

#[test]
fn issue_trigger_starts_the_first_stage_through_a_plain_workflow() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/gated-stages");
    let bundle = ofs::load(&dir).expect("load");
    let res = compiler::compile(&bundle, &compiler::Options::default()).expect("compile");
    assert_eq!(res.files.len(), 5);
    assert_eq!(dispatch_targets(&res, "issue-to-pr.md"), ["issue-to-pr-start"]);
    let start = content(&res, "issue-to-pr-start.yml");
    assert!(start.contains("issue-to-pr-${{ inputs.next }}.lock.yml") && start.contains("- plan"), "{start}");
    assert!(!start.contains("aw_context"));
    gh_aw_compile(&res);
}

#[test]
fn invalid_blueprints_fail() {
    for (stages, want) in [
        ("{plan: {start: {to: x}, stages: {x: {prompt: x, to: end}}, to: end}}", "nested stages"),
        ("{plan: {prompt: x, to: plan}}", "restart itself"),
        ("{plan: {prompt: x}}", "has no `to`"),
        ("{plan: {prompt: x, to: a b}, a b: {prompt: x, to: end}}", "may only"),
        ("{plan: {prompt: {file: stages/../../x}, to: end}}", "inside the factory"),
        ("{plan: {prompt: {fil: x}, to: end}}", "prompt must be text"),
        ("{plan: {prompt: x, to: end}, b: {prompt: x, to: nowhere}}", "\"nowhere\""),
        ("{plan: {worker: nobody, prompt: x, to: end}}", "\"nobody\""),
        ("{plan: {prompt: x, to: end}, b: {extends: warp/core, to: end}}", "extends"),
    ] {
        let factory = format!("{}{stages}\n", SPLIT.trim_end().to_string() + " ");
        let err = compile_valid(&blueprint_files(&factory, "")).expect_err(want);
        assert!(format!("{err:#}").contains(want), "want {want:?}, got {err:#}");
    }
    let mut files = blueprint_files(&format!("{SPLIT}{GATED_STAGES}"), "");
    files.push(("automations/all-plan/automation.md", "---\nx-gh-aw: {split-stages: false}\n---\n".into()));
    let err = compile_valid(&files).expect_err("clash");
    assert!(err.to_string().contains("all-plan.md"), "{err:#}");
}

/// Runs a gate script with a fake gh that prints `reply` and logs its arguments.
#[cfg(unix)]
fn run_gate_script(script: &str, reply: &str, gh_fails: bool, env: &[(&str, &str)]) -> (bool, String) {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("tempdir");
    let gh = tmp.path().join("gh");
    let exit = i32::from(gh_fails);
    fs::write(&gh, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$GH_LOG\"\nprintf '%s\\n' \"$GH_REPLY\"\nexit {exit}\n")).expect("write");
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).expect("chmod");
    let log = tmp.path().join("log");
    let path = format!("{}:{}", tmp.path().display(), std::env::var("PATH").expect("PATH"));
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(script))
        .env("PATH", path)
        .env("GH_LOG", &log)
        .env("GITHUB_STEP_SUMMARY", &log)
        .env("GH_REPLY", reply)
        .envs([("GITHUB_REPOSITORY", "a/b"), ("GITHUB_RUN_ID", "1"), ("GITHUB_REF_NAME", "main")])
        .envs(env.iter().copied())
        .output()
        .expect("bash");
    (out.status.success(), fs::read_to_string(&log).unwrap_or_default())
}

#[cfg(unix)]
#[test]
fn gate_scripts_fail_closed() {
    let env = [("ENVIRONMENTS", "one two"), ("QUESTIONS", "Safe?"), ("NEXT", "build"), ("CONTEXT", "# fake heading")];
    for (reply, gh_fails, passes) in [("1", false, true), ("0", false, false), ("", false, false), ("1", true, false)] {
        let (ok, log) = run_gate_script("gate-check.sh", reply, gh_fails, &env);
        assert_eq!(ok, passes, "reply {reply:?}, gh fails: {gh_fails}");
        assert!(log.contains("    # fake heading"), "{log}");
    }

    let env = [("WORKFLOW", "all-build.lock.yml"), ("CONTEXT", "$(touch pwned) @file")];
    let (ok, log) = run_gate_script("gate-continue.sh", "approved by kim. Keep it small", false, &env);
    assert!(ok && log.contains("context=$(touch pwned) @file") && log.contains("Keep it small"), "{log}");
    let (ok, log) = run_gate_script("gate-continue.sh", "", true, &env);
    assert!(!ok && !log.contains("workflow\nrun"), "must not continue without the approvals:\n{log}");
}

const SCORER: &str = "---
name: S
workers: [planner]
labels: [{value: approve, score: 1.0, description: Ready.}, {value: block, score: 0}]
passingScore: 0.8
---
";

#[test]
fn spec_features_compile() {
    let on = "x-gh-aw: {enabled: true}\n";
    let scorer = |old: &str, new: &str| ("scorers/s/scorer.md", SCORER.replace(old, new));
    let schedule = "triggers: [{provider: schedule, event: cron_fired, schedule: {cron: \"@daily\"}}]";
    let automation = |fm: &str| ("automations/b/automation.md", format!("---\n{fm}\n---\n"));
    let pr = "worker: planner\ntriggers: [{provider: github, event: pull_request_opened}]";
    // extra factory yaml, extra files, generated file, wanted text, unwanted text, message
    for (factory, extra, file, want, not, message) in [
        ("", vec![scorer("", ""), automation(pr)], "scorer-s.md", "`approve` (score 1): Ready.", "f: all", "pull request runs of b"),
        ("", vec![scorer("", "")], "scorer-s.md", "", "workflow_run", "only run by hand"),
        ("", vec![scorer("passing", "samplingRate: 0\npassing"), automation(pr)], "scorer-s.md", "", "workflow_run", ""),
        ("", vec![scorer("passing", "samplingRate: 10\npassing"), automation(pr)], "scorer-s.md", "workflow_run", "~~", "samplingRate 10"),
        ("", vec![automation(schedule)], "b.md", "cron: 0 0 * * *", "~~", ""),
        ("networkPolicy: {}\n", vec![], "all.md", "network: {}", "~~", ""),
        ("", vec![("skills/team/deep/SKILL.md", "DEEP".into()), ("skills/team/deep/a/b.sh", "x".into())], "all.md", "### Skill: deep", "~~", "not a/b.sh"),
        ("", vec![("benchmarks/s.yaml", "name: s".into())], "all.md", "", "~~", "benchmarks are not compiled"),
        ("nam: x\nx-mine: y\n", vec![], "all.md", "", "~~", "factory.yaml: unknown key \"nam\" is ignored"),
    ] {
        let mut files = blueprint_files(&format!("{on}{factory}"), "");
        files.extend(extra);
        let (res, messages) = compile_valid(&files).expect("compile");
        let got = content(&res, file);
        assert!(got.contains(want) && !got.contains(not), "want {want:?}, not {not:?}:\n{got}");
        assert!(messages.contains(message) && !messages.contains("x-mine"), "want {message:?}:\n{messages}");
    }
}

#[test]
fn spec_violations_fail() {
    let hooks = "hooks: [{format: cursor, path: /x}]";
    let scorer = |old: &str, new: &str| ("scorers/s/scorer.md", SCORER.replace(old, new));
    for (factory, extra, want) in [
        (format!("{hooks}\n"), None, "hooks"),
        ("workerDefaults: {hooks: [{format: cursor}]}\n".into(), None, "hooks"),
        (String::new(), Some(("workers/w/worker.md", "---\nextends: shared/w\n---\n".to_string())), "extends"),
        (String::new(), Some(("imports/a.yaml", "source: a/b".into())), "imports"),
        (String::new(), Some(("automations/b/automation.md", "---\ntriggers: [{provider: schedule, event: cron_fired, schedule: {cron: \"@every 5m\"}}]\n---\n".into())), "@every 5m"),
        (String::new(), Some(("automations/b/automation.md", "---\nstage: plan\nworker: builder\n---\n".into())), "cannot set worker"),
        (String::new(), Some(scorer(", {value: block, score: 0}", "")), "at least 2"),
        (String::new(), Some(scorer("score: 0}", "score: 0.9}")), "below passingScore"),
        (String::new(), Some(scorer("value: block", "value: approve")), "more than once"),
        (String::new(), Some(scorer("workers: [planner]\n", "")), "exactly one of"),
        (String::new(), Some(scorer("workers: [planner]", "stages: [nope]")), "\"nope\""),
    ] {
        let mut files = blueprint_files(&format!("x-gh-aw: {{enabled: true}}\n{factory}"), "");
        files.extend(extra);
        let err = compile_valid(&files).expect_err(want);
        assert!(format!("{err:#}").contains(want), "want {want:?}, got {err:#}");
    }
}
