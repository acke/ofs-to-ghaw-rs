use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer};
use serde_yaml::{Mapping, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct FactoryBundle {
    pub root_dir: PathBuf,
    pub factory: Factory,
    pub workers: BTreeMap<String, Worker>,
    pub automations: BTreeMap<String, Automation>,
    pub runners: BTreeMap<String, Runner>,
    pub webhooks: BTreeMap<String, Webhook>,
    pub scorers: BTreeMap<String, Scorer>,
    pub stages: BTreeMap<String, StageFile>,
    pub skills: BTreeMap<String, Skill>,
    /// benchmarks/ exists; its content is not loaded.
    pub has_benchmarks: bool,
    /// Problems found while reading files, reported by `validate`.
    pub load_issues: Vec<Issue>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Factory {
    #[serde(default)]
    pub schema_version: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub code_forges: Vec<String>,
    #[serde(default)]
    pub repositories: Vec<Repository>,
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub mcp_servers: BTreeMap<String, McpServerEntry>,
    #[serde(default)]
    pub hooks: Vec<HookSource>,
    #[serde(default)]
    pub network_policy: Option<NetworkPolicy>,
    #[serde(default)]
    pub cloud_providers: BTreeMap<String, Value>,
    #[serde(default)]
    pub integrations: Vec<Value>,
    pub extends: Option<Value>,
    #[serde(default)]
    pub worker_defaults: Option<WorkerDefaults>,
    #[serde(default)]
    pub agent_defaults: Option<WorkerDefaults>,
    #[serde(default)]
    pub scorer_defaults: Option<ScorerDefaults>,
    #[serde(default)]
    pub blueprint: Option<Blueprint>,
    #[serde(default, rename = "x-gh-aw")]
    pub x_gh_aw: Option<Mapping>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Repository {
    pub owner: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "codeForge")]
    pub code_forge: Option<String>,
    pub url: Option<String>,
    pub repo: Option<String>,
    pub deferred: Option<bool>,
}

/// Declares an external hook configuration source (OFS §4).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSource {
    pub format: Option<String>,
    pub repository: Option<Repository>,
    pub path: Option<String>,
    pub strict: Option<bool>,
    pub on_ask: Option<String>,
    pub allow_deferred: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkPolicy {
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    #[serde(default)]
    pub denied_hosts: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct McpServerEntry {
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub allowed: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessConfig {
    #[serde(rename = "type")]
    pub harness_type: Option<String>,
    pub model: Option<String>,
    pub reasoning_level: Option<String>,
    /// `None` inherits; an empty mapping (`auth: null`) clears inherited auth.
    #[serde(default, deserialize_with = "null_as_empty")]
    pub auth: Option<Mapping>,
}

fn null_as_empty<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<Mapping>, D::Error> {
    Ok(Some(Option::<Mapping>::deserialize(d)?.unwrap_or_default()))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerDefaults {
    pub model: Option<String>,
    pub harness: Option<HarnessConfig>,
    pub runner: Option<String>,
    pub secrets: Option<Vec<String>>,
    pub mcp_servers: Option<BTreeMap<String, McpServerEntry>>,
    pub network_policy: Option<NetworkPolicy>,
    pub hooks: Option<Vec<HookSource>>,
    #[serde(default, rename = "x-gh-aw")]
    pub x_gh_aw: Option<Mapping>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScorerDefaults {
    pub model: Option<String>,
    pub harness: Option<HarnessConfig>,
    pub runner: Option<String>,
    pub secrets: Option<Vec<String>>,
    pub mcp_servers: Option<BTreeMap<String, McpServerEntry>>,
    #[serde(default, rename = "x-gh-aw")]
    pub x_gh_aw: Option<Mapping>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Blueprint {
    pub extends: Option<Value>,
    pub worker: Option<String>,
    pub start: Option<BlueprintStart>,
    #[serde(default)]
    pub stages: BTreeMap<String, BlueprintStage>,
}

/// The entry stage, or conditions that choose one.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlueprintStart {
    #[serde(default, deserialize_with = "edges")]
    pub to: Vec<BlueprintEdge>,
}

/// A leaf stage with a prompt, or a nested scope with its own stages.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlueprintStage {
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub worker: Option<String>,
    pub extends: Option<Value>,
    pub inputs: Option<String>,
    pub outputs: Option<String>,
    #[serde(default, deserialize_with = "stage_prompt")]
    pub prompt: StagePrompt,
    #[serde(default)]
    pub gates: BTreeMap<String, BlueprintGate>,
    #[serde(default, deserialize_with = "edges")]
    pub to: Vec<BlueprintEdge>,
    pub start: Option<BlueprintStart>,
    #[serde(default)]
    pub stages: BTreeMap<String, BlueprintStage>,
}

/// Inline text or `{ file: <path> }`. The loader reads `file` into `text`.
#[derive(Debug, Clone, Default)]
pub struct StagePrompt {
    pub text: String,
    pub file: Option<String>,
}

/// A transition, taken when its natural-language condition holds.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlueprintEdge {
    pub stage: String,
    #[serde(default)]
    pub when: String,
}

fn stage_prompt<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<StagePrompt, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(StagePrompt::default()),
        Value::String(text) => Ok(StagePrompt { text, file: None }),
        Value::Mapping(m) if m.get("file").and_then(Value::as_str).is_some_and(|f| !f.is_empty()) => Ok(StagePrompt {
            text: String::new(),
            file: m.get("file").and_then(Value::as_str).map(ToString::to_string),
        }),
        _ => Err(serde::de::Error::custom("prompt must be text or { file: <path> }")),
    }
}

/// Reads `to: next`, one unconditional edge, or a list of conditional edges.
fn edges<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<BlueprintEdge>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(Vec::new()),
        Value::String(stage) => Ok(vec![BlueprintEdge { stage, when: String::new() }]),
        list => serde_yaml::from_value(list).map_err(serde::de::Error::custom),
    }
}

impl Blueprint {
    /// Finds a stage at any depth, with the worker that runs it: its own, or that of the
    /// enclosing scope.
    pub fn stage(&self, name: &str) -> Option<(&BlueprintStage, Option<&str>)> {
        find_stage(&self.stages, name, self.worker.as_deref())
    }
}

fn find_stage<'a>(
    stages: &'a BTreeMap<String, BlueprintStage>,
    name: &str,
    scope_worker: Option<&'a str>,
) -> Option<(&'a BlueprintStage, Option<&'a str>)> {
    stages.iter().find_map(|(key, st)| {
        let worker = st.worker.as_deref().or(scope_worker);
        if key == name {
            return Some((st, worker));
        }
        find_stage(&st.stages, name, worker)
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlueprintGate {
    pub when: Option<String>,
    pub prompt: Option<String>,
    pub outputs: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StageFile {
    pub name: String,
    pub body: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Worker {
    #[serde(skip)]
    pub slug: String,
    #[serde(skip)]
    pub body: String,
    #[serde(skip)]
    pub skills: BTreeMap<String, Skill>,
    pub extends: Option<Value>,
    pub params: Option<Value>,
    pub description: Option<String>,
    pub worker_role: Option<String>,
    #[serde(default)]
    pub spawnable_by: Vec<String>,
    pub hooks: Option<Vec<HookSource>>,
    pub model: Option<String>,
    pub harness: Option<HarnessConfig>,
    pub runner: Option<String>,
    pub secrets: Option<Vec<String>>,
    pub mcp_servers: Option<BTreeMap<String, McpServerEntry>>,
    pub network_policy: Option<NetworkPolicy>,
    #[serde(default)]
    pub required_repos: Vec<Repository>,
    #[serde(default, rename = "x-gh-aw")]
    pub x_gh_aw: Option<Mapping>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    #[serde(skip)]
    pub slug: String,
    #[serde(skip)]
    pub body: String,
    pub extends: Option<Value>,
    pub display_name: Option<String>,
    pub enabled: Option<bool>,
    pub worker: Option<String>,
    pub stage: Option<String>,
    pub model: Option<String>,
    pub harness: Option<HarnessConfig>,
    pub runner: Option<String>,
    pub secrets: Option<Vec<String>>,
    pub mcp_servers: Option<BTreeMap<String, McpServerEntry>>,
    #[serde(default)]
    pub required_repos: Vec<Repository>,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    /// Names what runs this instead of gh-aw.
    #[serde(rename = "x-target")]
    pub x_target: Option<String>,
    #[serde(default, rename = "x-gh-aw")]
    pub x_gh_aw: Option<Mapping>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Trigger {
    pub provider: String,
    pub event: String,
    #[serde(default)]
    pub filter: BTreeMap<String, Value>,
    pub schedule: Option<InlineSchedule>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct InlineSchedule {
    pub name: Option<String>,
    pub cron: String,
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Runner {
    #[serde(skip)]
    pub slug: String,
    pub extends: Option<Value>,
    pub description: Option<String>,
    #[serde(default)]
    pub platform: Platform,
    /// Null entries are dropped.
    #[serde(default)]
    pub setup_commands: Vec<Option<String>>,
    pub instance_shape: Option<Mapping>,
    pub capabilities: Option<Mapping>,
    #[serde(default, rename = "x-gh-aw")]
    pub x_gh_aw: Option<Mapping>,
}

/// Selects the runner's OS, architecture, and OS-specific image or version.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Platform {
    /// linux (default), macos, windows
    pub os: Option<String>,
    pub arch: Option<String>,
    pub linux: Option<Mapping>,
    pub mac: Option<Mapping>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    #[serde(skip)]
    pub slug: String,
    pub auth_mode: Option<String>,
    pub signature_scheme: Option<String>,
    #[serde(default)]
    pub secret_name: String,
    pub delivery_id_header: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scorer {
    #[serde(skip)]
    pub slug: String,
    #[serde(skip)]
    pub body: String,
    #[serde(default)]
    pub name: String,
    pub description: Option<String>,
    #[serde(default)]
    pub workers: Vec<String>,
    #[serde(default)]
    pub stages: Vec<String>,
    pub scope_mode: Option<String>,
    pub extends: Option<Value>,
    pub output: Option<String>,
    #[serde(default)]
    pub labels: Vec<ScorerLabel>,
    pub passing_score: Option<f64>,
    pub sampling_rate: Option<f64>,
    pub model: Option<String>,
    pub runner: Option<String>,
    pub secrets: Option<Vec<String>>,
    pub mcp_servers: Option<BTreeMap<String, McpServerEntry>>,
    /// Names what runs this instead of gh-aw.
    #[serde(rename = "x-target")]
    pub x_target: Option<String>,
    #[serde(default, rename = "x-gh-aw")]
    pub x_gh_aw: Option<Mapping>,
}

/// One classification a scorer can return.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ScorerLabel {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub score: f64,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Skill {
    #[serde(default)]
    pub name: String,
    pub description: Option<String>,
    #[serde(skip)]
    pub body: String,
    /// Files next to SKILL.md, relative to it.
    #[serde(skip)]
    pub other_files: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct EffectiveConfig {
    pub worker: Option<Worker>,
    pub runner: Option<Runner>,
    pub model: Option<String>,
    pub harness: Option<HarnessConfig>,
    pub secrets: Vec<String>,
    pub mcp_servers: BTreeMap<String, McpServerEntry>,
    pub network_policy: Option<NetworkPolicy>,
    pub required_repos: Vec<Repository>,
    pub hooks: Vec<HookSource>,
    pub skills: Vec<Skill>,
    pub x_gh_aw: Mapping,
}

#[derive(Debug, Clone)]
pub struct Issue {
    pub severity: &'static str,
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}: {}", self.severity, self.path, self.message)
    }
}

pub fn parse_frontmatter(raw: &str) -> Result<(Option<&str>, String)> {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if !trimmed.starts_with("---\n") && !trimmed.starts_with("---\r\n") {
        return Ok((None, trimmed.trim().to_string()));
    }
    let after_open = if let Some(s) = trimmed.strip_prefix("---\r\n") {
        s
    } else {
        trimmed.strip_prefix("---\n").unwrap_or(trimmed)
    };
    let mut offset = 0usize;
    for line in after_open.split_inclusive('\n') {
        if line.trim() == "---" {
            let fm = &after_open[..offset];
            let body = after_open[offset + line.len()..].trim().to_string();
            return Ok((Some(fm), body));
        }
        offset += line.len();
    }
    bail!("unterminated YAML frontmatter")
}

pub fn load(root_dir: &Path) -> Result<FactoryBundle> {
    let root = fs::canonicalize(root_dir)
        .with_context(|| format!("resolve factory root {}", root_dir.display()))?;
    let factory_raw = fs::read_to_string(root.join("factory.yaml"))
        .with_context(|| format!("read {}", root.join("factory.yaml").display()))?;
    let mut load_issues = Vec::new();
    let mut factory: Factory = decode(&mut load_issues, "factory.yaml", &factory_raw).context("parse factory.yaml")?;
    if factory.extends.is_some() {
        bail!("factory.yaml: extends is not supported by this compiler; use the Go version (acke/ofs-to-ghaw)");
    }

    if root.join("imports").exists() {
        load_issues.push(Issue {
            severity: "error",
            path: "imports/".into(),
            message: "imports of shared components are not supported".into(),
        });
    }
    if let Some(bp) = &mut factory.blueprint {
        read_stage_prompts(&root, &mut bp.stages)?;
    }

    let mut bundle = FactoryBundle {
        has_benchmarks: root.join("benchmarks").exists(),
        load_issues,
        root_dir: root.clone(),
        factory,
        workers: BTreeMap::new(),
        automations: BTreeMap::new(),
        runners: BTreeMap::new(),
        webhooks: BTreeMap::new(),
        scorers: BTreeMap::new(),
        stages: BTreeMap::new(),
        skills: BTreeMap::new(),
    };

    load_skills_dir(&root.join("skills"), &mut bundle.skills)?;
    load_workers(&root, &mut bundle)?;
    load_automations(&root, &mut bundle)?;
    load_runners(&root, &mut bundle)?;
    load_webhooks(&root, &mut bundle)?;
    load_scorers(&root, &mut bundle)?;
    load_stages(&root, &mut bundle)?;

    Ok(bundle)
}

/// Parses YAML. A key the spec does not define is a warning, because a misspelled one would
/// otherwise be ignored. Keys starting with x- are extensions.
fn decode<T: serde::de::DeserializeOwned>(issues: &mut Vec<Issue>, path: &str, raw: &str) -> Result<T> {
    let value = serde_ignored::deserialize(serde_yaml::Deserializer::from_str(raw), |key| {
        if let serde_ignored::Path::Map { key, .. } = key
            && !key.starts_with("x-")
        {
            issues.push(Issue {
                severity: "warning",
                path: path.into(),
                message: format!("unknown key {key:?} is ignored"),
            });
        }
    })?;
    Ok(value)
}

/// Loads `prompt: { file }` references, which must stay inside the factory.
fn read_stage_prompts(root: &Path, stages: &mut BTreeMap<String, BlueprintStage>) -> Result<()> {
    for (name, st) in stages {
        if let Some(file) = &st.prompt.file {
            if !is_local(Path::new(file)) {
                bail!("stage {name}: prompt file {file:?} must be inside the factory");
            }
            st.prompt.text = fs::read_to_string(root.join(file))
                .with_context(|| format!("stage {name}: read prompt {file}"))?
                .trim()
                .to_string();
        }
        read_stage_prompts(root, &mut st.stages)?;
    }
    Ok(())
}

/// Whether a relative path stays below the directory it is joined to.
fn is_local(path: &Path) -> bool {
    let mut depth = 0i32;
    path.components().all(|c| {
        match c {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => depth -= 1,
            Component::RootDir | Component::Prefix(_) => return false,
        }
        depth >= 0
    })
}

fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = fs::read_dir(dir)
        .with_context(|| format!("read {}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

/// Finds SKILL.md files at any depth. A directory inside a skill belongs to it.
fn load_skills_dir(dir: &Path, out: &mut BTreeMap<String, Skill>) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for path in sorted_entries(dir)? {
        if !path.is_dir() {
            continue;
        }
        if path.join("SKILL.md").exists() {
            let skill = load_skill(&path)?;
            out.insert(skill.name.clone(), skill);
        } else {
            load_skills_dir(&path, out)?;
        }
    }
    Ok(())
}

fn load_skill(dir: &Path) -> Result<Skill> {
    let path = dir.join("SKILL.md");
    let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let (fm, body) = parse_frontmatter(&raw).with_context(|| format!("parse {}", path.display()))?;
    let mut skill: Skill = match fm {
        Some(f) if !f.trim().is_empty() => {
            serde_yaml::from_str(f).with_context(|| format!("unmarshal {}", path.display()))?
        }
        _ => Skill::default(),
    };
    if skill.name.is_empty() {
        skill.name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    }
    skill.body = body;
    list_files(dir, "", &mut skill.other_files)?;
    skill.other_files.retain(|f| f != "SKILL.md");
    Ok(skill)
}

fn list_files(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<()> {
    for path in sorted_entries(dir)? {
        let name = format!("{prefix}{}", path.file_name().unwrap_or_default().to_string_lossy());
        if path.is_dir() {
            list_files(&path, &format!("{name}/"), out)?;
        } else {
            out.push(name);
        }
    }
    Ok(())
}

fn load_workers(root: &Path, bundle: &mut FactoryBundle) -> Result<()> {
    let dir = root.join("workers");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let slug = entry.file_name().to_string_lossy().to_string();
        let path = entry.path().join("worker.md");
        if !path.exists() {
            continue;
        }
        let raw = fs::read_to_string(&path)?;
        let (fm, body) = parse_frontmatter(&raw)
            .with_context(|| format!("parse {}", path.display()))?;
        let mut worker: Worker = match fm {
            Some(f) if !f.trim().is_empty() => decode(&mut bundle.load_issues, &format!("workers/{slug}/worker.md"), f)
                .with_context(|| format!("unmarshal {}", path.display()))?,
            _ => Worker::default(),
        };
        worker.slug = slug.clone();
        worker.body = body;
        load_skills_dir(&entry.path().join("skills"), &mut worker.skills)?;
        bundle.workers.insert(slug, worker);
    }
    Ok(())
}

fn load_automations(root: &Path, bundle: &mut FactoryBundle) -> Result<()> {
    let dir = root.join("automations");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let slug = entry.file_name().to_string_lossy().to_string();
        let path = entry.path().join("automation.md");
        if !path.exists() {
            continue;
        }
        let raw = fs::read_to_string(&path)?;
        let (fm, body) = parse_frontmatter(&raw)
            .with_context(|| format!("parse {}", path.display()))?;
        let mut auto: Automation = match fm {
            Some(f) if !f.trim().is_empty() => decode(&mut bundle.load_issues, &format!("automations/{slug}/automation.md"), f)
                .with_context(|| format!("unmarshal {}", path.display()))?,
            _ => Automation::default(),
        };
        auto.slug = slug.clone();
        auto.body = body;
        bundle.automations.insert(slug, auto);
    }
    Ok(())
}

fn load_runners(root: &Path, bundle: &mut FactoryBundle) -> Result<()> {
    let dir = root.join("runners");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext != "yaml" && ext != "yml" {
            continue;
        }
        let slug = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let mut runner: Runner = decode(&mut bundle.load_issues, &format!("runners/{slug}.{ext}"), &fs::read_to_string(&path)?)
            .with_context(|| format!("unmarshal {}", path.display()))?;
        runner.slug = slug.clone();
        bundle.runners.insert(slug, runner);
    }
    Ok(())
}

fn load_webhooks(root: &Path, bundle: &mut FactoryBundle) -> Result<()> {
    let dir = root.join("webhooks");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext != "yaml" && ext != "yml" {
            continue;
        }
        let slug = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let mut wh: Webhook = decode(&mut bundle.load_issues, &format!("webhooks/{slug}.{ext}"), &fs::read_to_string(&path)?)
            .with_context(|| format!("unmarshal {}", path.display()))?;
        wh.slug = slug.clone();
        bundle.webhooks.insert(slug, wh);
    }
    Ok(())
}

fn load_scorers(root: &Path, bundle: &mut FactoryBundle) -> Result<()> {
    let dir = root.join("scorers");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let slug = entry.file_name().to_string_lossy().to_string();
        let path = entry.path().join("scorer.md");
        if !path.exists() {
            continue;
        }
        let raw = fs::read_to_string(&path)?;
        let (fm, body) = parse_frontmatter(&raw)
            .with_context(|| format!("parse {}", path.display()))?;
        let mut sc: Scorer = match fm {
            Some(f) if !f.trim().is_empty() => decode(&mut bundle.load_issues, &format!("scorers/{slug}/scorer.md"), f)
                .with_context(|| format!("unmarshal {}", path.display()))?,
            _ => Scorer::default(),
        };
        sc.slug = slug.clone();
        sc.body = body;
        bundle.scorers.insert(slug, sc);
    }
    Ok(())
}

fn load_stages(root: &Path, bundle: &mut FactoryBundle) -> Result<()> {
    let dir = root.join("stages");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let body = fs::read_to_string(&path)?.trim().to_string();
        bundle.stages.insert(name.clone(), StageFile { name, body });
    }
    Ok(())
}

impl FactoryBundle {
    pub fn foreman(&self) -> Option<&Worker> {
        self.workers
            .values()
            .find(|w| w.worker_role.as_deref() == Some("foreman"))
    }

    pub fn resolve_automation(&self, a: &Automation) -> EffectiveConfig {
        // A declared secrets or mcpServers value replaces the inherited one; empty clears it.
        let mut secrets = self.factory.secrets.clone();
        let mut mcp_servers = self.factory.mcp_servers.clone();
        let mut network_policy = self.factory.network_policy.clone();
        let mut x_gh_aw = self.factory.x_gh_aw.clone().unwrap_or_default();
        let mut model: Option<String> = None;
        let mut harness: Option<HarnessConfig> = None;
        let mut runner_name: Option<String> = None;
        let mut hooks = Vec::new();

        if let Some(wd) = self
            .factory
            .worker_defaults
            .as_ref()
            .or(self.factory.agent_defaults.as_ref())
        {
            (model, harness) = override_model(model, harness, wd.model.as_ref(), wd.harness.as_ref());
            if let Some(r) = &wd.runner {
                runner_name = Some(r.clone());
            }
            if let Some(v) = &wd.secrets {
                secrets = v.clone();
            }
            if let Some(v) = &wd.mcp_servers {
                mcp_servers = v.clone();
            }
            if let Some(np) = &wd.network_policy {
                network_policy = Some(np.clone());
            }
            hooks = wd.hooks.clone().unwrap_or_default();
            x_gh_aw = merge_ghaw(&x_gh_aw, wd.x_gh_aw.as_ref());
        }

        // The automation's worker, else the stage's, else the foreman (OFS §5.4).
        let stage_worker = || {
            let (_, worker) = self.factory.blueprint.as_ref()?.stage(a.stage.as_deref()?)?;
            worker
        };
        let worker = match a.worker.as_deref().filter(|w| !w.is_empty()).or_else(stage_worker) {
            Some(name) => self.workers.get(name).cloned(),
            None => self.foreman().cloned(),
        };

        if let Some(w) = &worker {
            (model, harness) = override_model(model, harness, w.model.as_ref(), w.harness.as_ref());
            if let Some(r) = &w.runner {
                runner_name = Some(r.clone());
            }
            if let Some(v) = &w.secrets {
                secrets = v.clone();
            }
            if let Some(v) = &w.mcp_servers {
                mcp_servers = v.clone();
            }
            if let Some(np) = &w.network_policy {
                network_policy = Some(np.clone());
            }
            if let Some(v) = &w.hooks {
                hooks = v.clone();
            }
            x_gh_aw = merge_ghaw(&x_gh_aw, w.x_gh_aw.as_ref());
        }
        // A worker cannot remove factory-level hooks.
        hooks.extend(self.factory.hooks.clone());

        (model, harness) = override_model(model, harness, a.model.as_ref(), a.harness.as_ref());
        if let Some(r) = &a.runner {
            runner_name = Some(r.clone());
        }
        if let Some(v) = &a.secrets {
            secrets = v.clone();
        }
        if let Some(v) = &a.mcp_servers {
            mcp_servers = v.clone();
        }
        x_gh_aw = merge_ghaw(&x_gh_aw, a.x_gh_aw.as_ref());

        let runner = runner_name
            .as_ref()
            .and_then(|n| self.runners.get(n).cloned());
        if let Some(r) = &runner {
            x_gh_aw = merge_ghaw(&x_gh_aw, r.x_gh_aw.as_ref());
        }

        let mut required_repos: Vec<Repository> = Vec::new();
        let worker_repos = worker.iter().flat_map(|w| &w.required_repos);
        for repo in worker_repos.chain(&a.required_repos) {
            if !required_repos.contains(repo) {
                required_repos.push(repo.clone());
            }
        }

        let mut skill_map = self.skills.clone();
        if let Some(w) = &worker {
            for (k, v) in &w.skills {
                skill_map.insert(k.clone(), v.clone());
            }
        }

        EffectiveConfig {
            worker,
            runner,
            model,
            harness,
            secrets,
            mcp_servers,
            network_policy,
            required_repos,
            hooks,
            skills: skill_map.into_values().collect(),
            x_gh_aw,
        }
    }

    pub fn resolve_scorer(&self, sc: &Scorer) -> EffectiveConfig {
        let mut secrets = self.factory.secrets.clone();
        let mut mcp_servers = self.factory.mcp_servers.clone();
        let network_policy = self.factory.network_policy.clone();
        let mut x_gh_aw = self.factory.x_gh_aw.clone().unwrap_or_default();
        let mut model: Option<String> = None;
        let mut harness: Option<HarnessConfig> = None;
        let mut runner_name: Option<String> = None;


        if let Some(sd) = &self.factory.scorer_defaults {
            (model, harness) = override_model(model, harness, sd.model.as_ref(), sd.harness.as_ref());
            if let Some(r) = &sd.runner {
                runner_name = Some(r.clone());
            }
            if let Some(v) = &sd.secrets {
                secrets = v.clone();
            }
            if let Some(v) = &sd.mcp_servers {
                mcp_servers = v.clone();
            }
            x_gh_aw = merge_ghaw(&x_gh_aw, sd.x_gh_aw.as_ref());
        }

        (model, harness) = override_model(model, harness, sc.model.as_ref(), None);
        if let Some(r) = &sc.runner {
            runner_name = Some(r.clone());
        }
        if let Some(v) = &sc.secrets {
            secrets = v.clone();
        }
        if let Some(v) = &sc.mcp_servers {
            mcp_servers = v.clone();
        }
        x_gh_aw = merge_ghaw(&x_gh_aw, sc.x_gh_aw.as_ref());

        let runner = runner_name
            .as_ref()
            .and_then(|n| self.runners.get(n).cloned());
        if let Some(r) = &runner {
            x_gh_aw = merge_ghaw(&x_gh_aw, r.x_gh_aw.as_ref());
        }

        EffectiveConfig {
            worker: None,
            runner,
            model,
            harness,
            secrets,
            mcp_servers,
            network_policy,
            required_repos: Vec::new(),
            hooks: Vec::new(),
            skills: Vec::new(),
            x_gh_aw,
        }
    }
}

pub fn validate(b: &FactoryBundle) -> Vec<Issue> {
    let mut issues = b.load_issues.clone();
    let add = |issues: &mut Vec<Issue>, severity: &'static str, path: &str, msg: String| {
        issues.push(Issue {
            severity,
            path: path.to_string(),
            message: msg,
        });
    };

    if b.factory.schema_version.trim().is_empty() {
        add(&mut issues, "error", "factory.yaml", "schemaVersion is required (expected \"0.2.0\")".into());
    } else if !b.factory.schema_version.starts_with("0.2") {
        add(
            &mut issues,
            "warning",
            "factory.yaml",
            format!("schemaVersion {:?} differs from OFS v0.2.0", b.factory.schema_version),
        );
    }
    if b.factory.name.trim().is_empty() {
        add(&mut issues, "error", "factory.yaml", "name is required".into());
    }
    if b.factory.repositories.is_empty() {
        add(&mut issues, "error", "factory.yaml", "repositories must declare at least one repository".into());
    }

    let mut foremen = 0usize;
    for (slug, w) in &b.workers {
        let p = format!("workers/{slug}/worker.md");
        if w.worker_role.as_deref() == Some("foreman") {
            foremen += 1;
        }
        if let Some(r) = &w.runner
            && !b.runners.contains_key(r)
        {
            add(&mut issues, "error", &p, format!("unknown runner {r:?}"));
        }
        if w.model.is_some() && w.harness.is_some() {
            add(&mut issues, "error", &p, "model and harness are mutually exclusive per OFS §5.2".into());
        }
    }
    if !b.workers.is_empty() && foremen != 1 {
        add(
            &mut issues,
            "error",
            "workers/",
            format!("expected exactly 1 worker with workerRole: foreman, found {foremen}"),
        );
    }

    if let Some(bp) = &b.factory.blueprint {
        if let Some(w) = &bp.worker
            && !b.workers.contains_key(w)
        {
            add(&mut issues, "error", "factory.yaml", format!("blueprint.worker {w:?} not found in workers/"));
        }
        if bp.extends.is_some() {
            add(&mut issues, "error", "factory.yaml", "blueprint.extends is not supported".into());
        }
        validate_scope(b, "blueprint", bp.start.as_ref(), &bp.stages, &mut |msg| {
            add(&mut issues, "error", "factory.yaml", msg);
        });
    }

    for (slug, a) in &b.automations {
        let p = format!("automations/{slug}/automation.md");
        if let Some(w) = &a.worker
            && !b.workers.contains_key(w)
        {
            add(&mut issues, "error", &p, format!("unknown worker {w:?}"));
        }
        if let Some(r) = &a.runner
            && !b.runners.contains_key(r)
        {
            add(&mut issues, "error", &p, format!("unknown runner {r:?}"));
        }
        if let Some(st) = &a.stage {
            if a.worker.is_some() || a.model.is_some() || a.harness.is_some() || a.runner.is_some()
                || a.secrets.is_some() || a.mcp_servers.is_some() || !a.required_repos.is_empty()
            {
                add(&mut issues, "error", &p, "an automation with a stage cannot set worker, model, harness, runner, secrets, mcpServers or requiredRepos (OFS §5.4)".into());
            }
            let has_stage = b.stages.contains_key(st) || b.factory.blueprint.as_ref().is_some_and(|bp| bp.stage(st).is_some());
            if !has_stage {
                add(&mut issues, "error", &p, format!("unknown stage {st:?}"));
            }
        }
        if a.triggers.is_empty() {
            add(&mut issues, "warning", &p, "automation declares no triggers; will compile to workflow_dispatch only".into());
        }
        for (idx, t) in a.triggers.iter().enumerate() {
            if t.provider.is_empty() || t.event.is_empty() {
                add(&mut issues, "error", &p, format!("triggers[{idx}] requires both provider and event"));
            }
            if t.provider == "schedule"
                && t.event == "cron_fired"
                && t.schedule.as_ref().is_none_or(|s| s.cron.trim().is_empty())
            {
                add(&mut issues, "error", &p, format!("triggers[{idx}] schedule/cron_fired requires schedule.cron"));
            }
        }
    }

    let extended = (b.workers.iter().map(|(slug, w)| (format!("workers/{slug}/worker.md"), &w.extends)))
        .chain(b.automations.iter().map(|(slug, a)| (format!("automations/{slug}/automation.md"), &a.extends)))
        .chain(b.runners.iter().map(|(slug, r)| (format!("runners/{slug}.yaml"), &r.extends)))
        .chain(b.scorers.iter().map(|(slug, sc)| (format!("scorers/{slug}/scorer.md"), &sc.extends)));
    for (path, extends) in extended {
        if extends.is_some() {
            add(&mut issues, "error", &path, "extends is not supported here".into());
        }
    }

    for (slug, wh) in &b.webhooks {
        if wh.secret_name.trim().is_empty() {
            add(&mut issues, "error", &format!("webhooks/{slug}.yaml"), "secretName is required".into());
        }
    }

    for (slug, sc) in &b.scorers {
        let p = format!("scorers/{slug}/scorer.md");
        if sc.name.trim().is_empty() {
            add(&mut issues, "error", &p, "name is required".into());
        }
        validate_scorer(b, sc, &mut |msg| add(&mut issues, "error", &p, msg));
        if let Some(r) = &sc.runner
            && !b.runners.contains_key(r)
        {
            add(&mut issues, "error", &p, format!("unknown runner {r:?}"));
        }
        for w in &sc.workers {
            if !b.workers.contains_key(w) {
                add(&mut issues, "error", &p, format!("unknown worker {w:?} in scorer.workers"));
            }
        }
    }

    issues
}

/// Checks a scorer's target and labels.
fn validate_scorer(b: &FactoryBundle, sc: &Scorer, err: &mut dyn FnMut(String)) {
    let scope_mode = sc.scope_mode.as_deref().is_some_and(|m| !m.is_empty());
    let targets = [!sc.workers.is_empty(), !sc.stages.is_empty(), scope_mode];
    if targets.iter().filter(|set| **set).count() != 1 {
        err("set exactly one of workers, stages, or scopeMode: task".into());
    }
    for name in &sc.stages {
        if b.factory.blueprint.as_ref().and_then(|bp| bp.stage(name)).is_none() {
            err(format!("unknown stage {name:?} in scorer.stages"));
        }
    }
    let Some(passing) = sc.passing_score else {
        return err("passingScore is required".into());
    };
    if sc.labels.len() < 2 {
        return err("labels needs at least 2 entries".into());
    }
    for (i, l) in sc.labels.iter().enumerate() {
        if sc.labels[..i].iter().any(|other| other.value == l.value) {
            err(format!("label {:?} is used more than once", l.value));
        }
    }
    let passes = |l: &ScorerLabel| l.score >= passing;
    if sc.labels.iter().all(passes) || !sc.labels.iter().any(passes) {
        err("labels needs one score at or above passingScore and one below passingScore".into());
    }
}

/// Checks a scope's references. It starts at one of its own stages, and transitions target
/// a sibling stage or "end".
fn validate_scope(
    b: &FactoryBundle,
    at: &str,
    start: Option<&BlueprintStart>,
    stages: &BTreeMap<String, BlueprintStage>,
    err: &mut dyn FnMut(String),
) {
    for edge in start.iter().flat_map(|s| &s.to) {
        if !stages.contains_key(&edge.stage) {
            err(format!("{at}: start.to {:?} is not one of its stages", edge.stage));
        }
    }
    for (name, st) in stages {
        let at = format!("blueprint stage {name}");
        if st.extends.is_some() {
            err(format!("{at}: extends is not supported"));
        }
        if let Some(w) = &st.worker
            && !b.workers.contains_key(w)
        {
            err(format!("{at}: worker {w:?} not found in workers/"));
        }
        for edge in &st.to {
            if edge.stage != "end" && !stages.contains_key(&edge.stage) {
                err(format!("{at}: transition to unknown stage {:?}", edge.stage));
            }
        }
        validate_scope(b, &at, st.start.as_ref(), &st.stages, err);
    }
}

pub fn has_errors(issues: &[Issue]) -> bool {
    issues.iter().any(|i| i.severity == "error")
}

/// Applies one level's model or harness to the inherited selection. They are mutually
/// exclusive: model replaces an inherited harness, and harness an inherited model.
fn override_model(
    model: Option<String>,
    harness: Option<HarnessConfig>,
    over_model: Option<&String>,
    over: Option<&HarnessConfig>,
) -> (Option<String>, Option<HarnessConfig>) {
    match (over_model.filter(|m| !m.is_empty()), over) {
        (Some(m), _) => (Some(m.clone()), over.cloned()),
        (None, Some(_)) => (None, merge_harness(harness, over)),
        (None, None) => (model, harness),
    }
}

fn merge_harness(base: Option<HarnessConfig>, over: Option<&HarnessConfig>) -> Option<HarnessConfig> {
    let Some(o) = over else {
        return base;
    };
    let mut out = base.unwrap_or_default();
    if let Some(t) = &o.harness_type {
        if out.harness_type.as_ref().is_some_and(|b| !b.eq_ignore_ascii_case(t)) {
            out = HarnessConfig::default();
        }
        out.harness_type = Some(t.clone());
    }
    if let Some(m) = o.model.as_ref().filter(|m| !m.is_empty()) {
        out.model = Some(m.clone());
    }
    if let Some(rl) = &o.reasoning_level {
        out.reasoning_level = Some(rl.clone());
    }
    if o.auth.is_some() {
        out.auth = o.auth.clone();
    }
    Some(out)
}

/// Overlays one gh-aw frontmatter mapping on another. Step lists, imports and
/// protected-files append. Maps merge one level deep, except engine, environment and
/// concurrency, which replace like every other value.
pub fn merge_ghaw(base: &Mapping, over: Option<&Mapping>) -> Mapping {
    let mut out = base.clone();
    for (k, v) in over.into_iter().flatten() {
        let key = k.as_str().unwrap_or_default();
        let replaces = matches!(key, "engine" | "environment" | "concurrency");
        let appends = matches!(
            key,
            "imports" | "pre-steps" | "steps" | "pre-agent-steps" | "post-steps" | "protected-files"
        );
        match (out.get_mut(k), v) {
            (Some(Value::Mapping(b)), Value::Mapping(o)) if !replaces => b.extend(o.clone()),
            (Some(Value::Sequence(b)), Value::Sequence(o)) if appends => b.extend(o.clone()),
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out
}
