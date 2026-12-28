use std::collections::BTreeMap;

use anyhow::{Result, bail};

use crate::compiler::{TriggerGuard, push_unique};

pub(crate) type Filters = BTreeMap<&'static str, Vec<String>>;

/// What one trigger contributes to an event that has a single filter block.
pub(crate) struct Alternative {
    pub guard: TriggerGuard,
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
    let mut kept: Vec<&Alternative> = Vec::new();
    for a in alts {
        if !kept.iter().any(|k| k.covers(a)) {
            kept.retain(|k| !a.covers(k));
            kept.push(a);
        }
    }

    let mut merged = Filters::new();
    for a in &kept {
        for (key, values) in &a.filters {
            let list = merged.entry(key).or_default();
            for v in values {
                push_unique(list, v);
            }
        }
    }

    let mut differ: Vec<&str> = Vec::new();
    let first = kept[0];
    if kept.iter().any(|a| a.guard.event != first.guard.event || !same_list(&a.guard.conds, &first.guard.conds)) {
        differ.push("if");
    }
    for (key, values) in &merged {
        if kept.iter().any(|a| !same_list(list(a, key), list(first, key))) {
            if negated(values) {
                bail!("on.{event}: triggers have different {key} with negated patterns, which cannot be combined; split them into separate automations");
            }
            differ.push(key);
        }
    }
    if differ.len() > 1 {
        bail!("on.{event}: triggers differ in {}, which one filter block cannot combine without changing when the workflow runs; split them into separate automations", differ.join(" and "));
    }
    Ok(merged)
}

fn list<'a>(a: &'a Alternative, key: &str) -> &'a [String] {
    a.filters.get(key).map(Vec::as_slice).unwrap_or_default()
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
