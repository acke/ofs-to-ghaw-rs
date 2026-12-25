//! Writes a blueprint into the prompt of the one agent that plays all of its stages.

use crate::compiler::{Diagnostic, warning};
use crate::ofs::{Automation, BlueprintStage, BlueprintStart, EffectiveConfig, FactoryBundle};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Whether an automation without a stage runs the blueprint. The blueprint's worker drives
/// it, so an automation for another worker does not (OFS §5.3).
pub fn follows(b: &FactoryBundle, eff: &EffectiveConfig) -> bool {
    let Some(bp) = b.factory.blueprint.as_ref().filter(|bp| !bp.stages.is_empty()) else {
        return false;
    };
    let driver = bp.worker.as_ref().and_then(|w| b.workers.get(w)).or_else(|| b.foreman());
    eff.worker.as_ref().map(|w| &w.slug) == driver.map(|w| &w.slug)
}

/// Whether hooks apply to the worker of any stage this automation runs.
pub fn stages_have_hooks(b: &FactoryBundle, a: &Automation, eff: &EffectiveConfig) -> bool {
    fn hooked(b: &FactoryBundle, stages: &BTreeMap<String, BlueprintStage>) -> bool {
        stages.values().any(|st| {
            let own = st.worker.as_ref().is_some_and(|w| {
                let run = Automation { worker: Some(w.clone()), ..Default::default() };
                !b.resolve_automation(&run).hooks.is_empty()
            });
            own || hooked(b, &st.stages)
        })
    }
    let Some(bp) = &b.factory.blueprint else {
        return false;
    };
    match &a.stage {
        Some(stage) => bp.stage(stage).is_some_and(|(st, _)| hooked(b, &st.stages)),
        None => follows(b, eff) && hooked(b, &bp.stages),
    }
}

/// Warns about blueprint semantics that prompt text cannot provide.
pub fn limits(b: &FactoryBundle, a: &Automation, eff: &EffectiveConfig) -> Vec<Diagnostic> {
    fn visit(name: &str, st: &BlueprintStage, runs_as: Option<&str>, gates: &mut Vec<String>, workers: &mut Vec<String>) {
        gates.extend(st.gates.keys().map(|gate| format!("{name}/{gate}")));
        if let Some(w) = st.worker.as_deref().filter(|w| Some(*w) != runs_as) {
            workers.push(format!("{name} ({w})"));
        }
        for (child, st) in &st.stages {
            visit(child, st, runs_as, gates, workers);
        }
    }
    let (mut gates, mut workers) = (Vec::new(), Vec::new());
    let runs_as = eff.worker.as_ref().map(|w| w.slug.as_str());
    if let Some(bp) = &b.factory.blueprint {
        if let Some(stage) = &a.stage {
            if let Some((st, _)) = bp.stage(stage) {
                visit(stage, st, runs_as, &mut gates, &mut workers);
            }
        } else if follows(b, eff) {
            for (name, st) in &bp.stages {
                visit(name, st, runs_as, &mut gates, &mut workers);
            }
        }
    }

    let mut diags = Vec::new();
    if !gates.is_empty() {
        diags.push(warning(&a.slug, format!(
            "gates ({}) are only prompt text: nothing stops the agent from continuing without approval. x-gh-aw.split-stages: true enforces them",
            gates.join(", ")
        )));
    }
    if !workers.is_empty() {
        diags.push(warning(&a.slug, format!(
            "one agent runs every stage, so these stages do not use their own worker's model, skills or permissions: {}",
            workers.join(", ")
        )));
    }
    diags
}

/// Says where a scope begins. The first condition that holds wins.
fn describe_start(start: &BlueprintStart) -> String {
    let parts: Vec<String> = start
        .to
        .iter()
        .map(|edge| {
            let mut part = format!("Start at `{}`", edge.stage);
            if !edge.when.trim().is_empty() {
                let _ = write!(part, " when {}", edge.when.trim());
            }
            format!("{}.", part.strip_suffix('.').unwrap_or(&part))
        })
        .collect();
    parts.join(" Otherwise: ")
}

pub fn render(sb: &mut String, b: &FactoryBundle) {
    let Some(bp) = &b.factory.blueprint else {
        return;
    };
    sb.push_str("## Blueprint workflow\n\n");
    if let Some(start) = &bp.start {
        let _ = writeln!(sb, "{} Follow transitions in order.\n", describe_start(start));
    }
    for name in bp.stages.keys() {
        render_stage(sb, b, name, true);
    }
}

/// Writes a stage, the stages nested in it, and its stages/<name>.md text. `routing`
/// includes its gates and transitions.
pub fn render_stage(sb: &mut String, b: &FactoryBundle, name: &str, routing: bool) {
    let _ = writeln!(sb, "### Stage: {name}\n");
    let none = BlueprintStage::default();
    let st = b.factory.blueprint.as_ref().and_then(|bp| bp.stage(name)).map_or(&none, |(st, _)| st);
    let mut item = |label: &str, text: &str| {
        if !text.trim().is_empty() {
            let _ = writeln!(sb, "- **{label}**: {}", text.trim());
        }
    };
    item("Inputs", st.inputs.as_deref().unwrap_or(""));
    item("Outputs", st.outputs.as_deref().unwrap_or(""));
    if st.prompt.file.is_none() {
        item("Instructions", &st.prompt.text);
    }
    if routing {
        for (gate, g) in &st.gates {
            let text = |s: &Option<String>| s.as_deref().unwrap_or("").trim().to_string();
            let when = match text(&g.when) {
                w if w.is_empty() => "always".to_string(),
                w => format!("when {w}"),
            };
            item(
                &format!("Human gate `{gate}`"),
                &format!("{when}, stop and ask a human: {} Expected answer: {}", text(&g.prompt), text(&g.outputs)),
            );
        }
        for edge in &st.to {
            if edge.when.is_empty() {
                item("Next", &format!("`{}`", edge.stage));
            } else {
                item(&format!("Transition to `{}`", edge.stage), &edge.when);
            }
        }
    }
    if let Some(start) = st.start.as_ref().filter(|_| !st.stages.is_empty()) {
        let names: Vec<&str> = st.stages.keys().map(String::as_str).collect();
        item("Contains", &format!("the stages {}. {}", names.join(", "), describe_start(start)));
    }
    sb.push('\n');

    let text = match &st.prompt.file {
        Some(_) => st.prompt.text.as_str(),
        None => b.stages.get(name).map_or("", |sf| sf.body.as_str()),
    };
    if !text.is_empty() {
        let _ = writeln!(sb, "{text}\n");
    }
    for child in st.stages.keys() {
        render_stage(sb, b, child, routing);
    }
}
