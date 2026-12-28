use std::collections::BTreeMap;

use anyhow::{Result, anyhow, bail};

use crate::compiler::{TriggerGuard, push_unique};

pub(crate) type Filters = BTreeMap<&'static str, Vec<String>>;

/// What one trigger contributes to an event that has a single filter block.
pub(crate) struct Alternative {
    /// How the author can find the trigger, for errors.
    pub trigger: String,
    pub guard: TriggerGuard,
    /// What the `if:` guard was built from, as the author wrote it.
    pub when: Filters,
    /// An absent key matches everything.
    pub filters: Filters,
}

impl Alternative {
    /// Whether this fires whenever `other` does.
    fn covers(&self, other: &Self) -> bool {
        self.guard.event == other.guard.event
            && subset(&self.guard.conds, &other.guard.conds)
            && self.filters.iter().all(|(key, values)| {
                other.filters.get(key).is_some_and(|theirs| {
                    same_list(theirs, values) || !negated(values) && !negated(theirs) && subset(theirs, values)
                })
            })
    }
}

/// Returns the filter block that, with the `if:` guard, matches what the triggers match between
/// them. It is exact if, once covered triggers are dropped, the rest differ only in the guard or
/// in one filter. Anything else is an error rather than a wider or narrower run.
pub(crate) fn merge_filters(event: &str, alts: &[Alternative]) -> Result<Filters> {
    if event == "workflow_run" {
        let unnamed = |a: &&Alternative| !a.filters.contains_key("workflows");
        if let Some(a) = alts.iter().find(unnamed)
            && !alts.iter().all(|a| unnamed(&a))
        {
            bail!(
                "on.{event}: trigger {} has no filter.workflows, so it means every workflow, which GitHub cannot express; name its workflows",
                a.trigger
            );
        }
    }

    let mut kept: Vec<&Alternative> = Vec::new();
    for a in alts {
        if !kept.iter().any(|k| k.covers(a)) {
            kept.retain(|k| !a.covers(k));
            kept.push(a);
        }
    }

    let first = kept[0];
    let mut differ: Vec<&str> = ["type", "merged", "labels", "repos"]
        .into_iter()
        .filter(|key| kept.iter().any(|a| !same_list(list(&a.when, key), list(&first.when, key))))
        .collect();
    // The guard ORs the triggers, so all it holds counts as one difference.
    let guards = differ.len().min(1);

    let mut merged = first.filters.clone();
    let mut filters = 0;
    for key in ["branches", "paths", "workflows"] {
        if kept.iter().all(|a| same_list(list(&a.filters, key), list(&first.filters, key))) {
            continue;
        }
        let mut union = Vec::new();
        for v in kept.iter().flat_map(|a| list(&a.filters, key)) {
            push_unique(&mut union, v);
        }
        if negated(&union) {
            return Err(clash(event, &kept, &format!("have different {key} with negated patterns, which cannot be combined")));
        }
        merged.insert(key, union);
        differ.push(key);
        filters += 1;
    }
    if guards + filters > 1 {
        let problem = format!(
            "differ in {}, which one filter block cannot combine without changing when the workflow runs",
            and_list(&differ)
        );
        return Err(clash(event, &kept, &problem));
    }
    Ok(merged)
}

fn clash(event: &str, alts: &[&Alternative], problem: &str) -> anyhow::Error {
    let names: Vec<&str> = alts.iter().map(|a| a.trigger.as_str()).collect();
    anyhow!(
        "on.{event}: triggers {} {problem}; make them agree, set x-gh-aw.on.{event}, or split them into separate automations (an event that matches several of them then starts several runs)",
        and_list(&names)
    )
}

fn and_list(items: &[&str]) -> String {
    match items {
        [rest @ .., before, last] => {
            let mut head = rest.to_vec();
            head.push(before);
            format!("{} and {last}", head.join(", "))
        }
        _ => items.concat(),
    }
}

fn list<'a>(filters: &'a Filters, key: &str) -> &'a [String] {
    filters.get(key).map(Vec::as_slice).unwrap_or_default()
}

fn subset(a: &[String], b: &[String]) -> bool {
    a.iter().all(|v| b.contains(v))
}

/// Ignores order, except where a negated pattern makes it matter.
fn same_list(a: &[String], b: &[String]) -> bool {
    a == b || !negated(a) && !negated(b) && subset(a, b) && subset(b, a)
}

fn negated(patterns: &[String]) -> bool {
    patterns.iter().any(|p| p.starts_with('!'))
}
