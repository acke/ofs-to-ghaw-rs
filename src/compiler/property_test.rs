//! Checks merged triggers against a model of which GitHub events a filter block lets through.

use super::*;
use crate::ofs::Trigger;

#[derive(Debug, Clone, Default)]
struct Event {
    name: &'static str,
    action: &'static str,
    branch: &'static str,
    tag: &'static str,
    path: &'static str,
    workflow: &'static str,
    label: &'static str,
    repo: &'static str,
    merged: bool,
}

fn matches(patterns: &[String], value: &str) -> bool {
    let mut hit = false;
    for p in patterns {
        let (glob, negate) = p.strip_prefix('!').map_or((p.as_str(), false), |g| (g, true));
        if glob == value || glob.strip_suffix("**").is_some_and(|prefix| value.starts_with(prefix)) {
            hit = !negate;
        }
    }
    hit
}

fn passes(filters: &BTreeMap<String, Vec<String>>, e: &Event) -> bool {
    let branches = filters.get("branches");
    if e.name == "push" && !e.tag.is_empty() {
        // Path filters are not evaluated for tags; a branch filter alone excludes them.
        return filters.get("tags").map_or(branches.is_none(), |tags| matches(tags, e.tag));
    }
    let branch_ok = e.name == "pull_request"
        || branches.map_or(!filters.contains_key("tags"), |b| matches(b, e.branch));
    branch_ok
        && filters.get("paths").is_none_or(|p| matches(p, e.path))
        && filters.get("workflows").is_none_or(|w| w.iter().any(|w| w == e.workflow))
}

/// What one OFS trigger asks for.
fn declared(t: &Trigger, e: &Event) -> bool {
    let (name, mut action) = if let Some(action) = t.event.strip_prefix("pull_request_") {
        ("pull_request", action)
    } else if t.event == "workflow_run_completed" {
        ("workflow_run", "completed")
    } else {
        ("push", "")
    };
    if action == "merged" {
        if !e.merged {
            return false;
        }
        action = "closed";
    }
    let want = |key: &str| filter_str_vec(&t.filter, key);
    let listed = |key: &str, value: &str| want(key).is_empty() || want(key).iter().any(|v| v == value);
    if e.name != name || e.action != action || !listed("repos", e.repo) || !listed("labels", e.label) {
        return false;
    }
    let mut filters: BTreeMap<String, Vec<String>> = ["branches", "paths", "workflows"]
        .into_iter()
        .map(|key| (key.to_string(), want(key)))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    if name == "workflow_run" {
        filters.entry("branches".into()).or_insert_with(|| vec!["main".into()]);
    }
    passes(&filters, e)
}

/// Evaluates the subset of the expression language that the guards use.
struct Expr<'a> {
    rest: &'a str,
    event: &'a Event,
}

impl Expr<'_> {
    fn eat(&mut self, token: &str) -> bool {
        match self.rest.trim_start().strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn or(&mut self) -> bool {
        let mut value = self.and();
        while self.eat("||") {
            value |= self.and();
        }
        value
    }

    fn and(&mut self) -> bool {
        let mut value = self.term();
        while self.eat("&&") {
            value &= self.term();
        }
        value
    }

    fn term(&mut self) -> bool {
        if self.eat("(") {
            let value = self.or();
            assert!(self.eat(")"), "unclosed: {}", self.rest);
            return value;
        }
        let left = self.atom();
        assert!(self.eat("=="), "expected ==: {}", self.rest);
        left == self.atom()
    }

    fn atom(&mut self) -> String {
        if self.eat("'") {
            let (value, rest) = self.rest.split_once('\'').expect("closing quote");
            self.rest = rest;
            return value.into();
        }
        let text = self.rest.trim_start();
        let end = text.find([' ', ')']).unwrap_or(text.len());
        let (word, rest) = text.split_at(end);
        self.rest = rest;
        let e = self.event;
        match word {
            "true" => "true".into(),
            "github.event_name" => e.name.into(),
            "github.event.action" => e.action.into(),
            "github.repository" => e.repo.into(),
            "github.event.label.name" => e.label.into(),
            "github.event.pull_request.merged" => e.merged.to_string(),
            other => panic!("unknown value {other:?}"),
        }
    }
}

fn compiled(res: &TriggerCompiled, e: &Event) -> bool {
    let Some(Value::Mapping(cfg)) = res.on.get(e.name) else {
        return false;
    };
    let filters: BTreeMap<String, Vec<String>> =
        cfg.iter().map(|(k, v)| (k.as_str().expect("key").to_string(), str_vec(v))).collect();
    if filters.get("types").is_some_and(|types| !types.iter().any(|t| t == e.action)) || !passes(&filters, e) {
        return false;
    }
    res.if_expr.as_ref().is_none_or(|expr| {
        let rest = expr.strip_prefix("${{").and_then(|x| x.strip_suffix("}}")).expect("expression");
        Expr { rest, event: e }.or()
    })
}

fn events() -> Vec<Event> {
    let mut events = Vec::new();
    for repo in ["o/a", "o/b", "o/c"] {
        for path in ["a/x", "a/y", "b/x"] {
            let base = Event { repo, path, ..Default::default() };
            for branch in ["main", "dev", "release/1"] {
                events.push(Event { name: "push", branch, ..base.clone() });
                for workflow in ["ci", "lint"] {
                    events.push(Event { name: "workflow_run", action: "completed", branch, workflow, ..base.clone() });
                }
            }
            events.push(Event { name: "push", tag: "v1", ..base.clone() });
            for action in ["opened", "closed", "labeled"] {
                for label in ["bug", "docs"] {
                    for merged in [false, true] {
                        events.push(Event { name: "pull_request", action, label, merged, ..base.clone() });
                    }
                }
            }
        }
    }
    events
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }

    /// Asks for the same as `t` with its lists reordered and repeated, and may then drop
    /// one filter, so that equal lists written differently meet often.
    fn rewritten(&mut self, t: &Trigger) -> Trigger {
        let mut t = t.clone();
        for value in t.filter.values_mut() {
            let mut list = str_vec(value);
            if !list.iter().any(|p| p.starts_with('!')) {
                list.reverse();
                if self.below(2) == 0 {
                    list.push(list[0].clone());
                }
                *value = v_strings(&list);
            }
        }
        if self.below(2) == 0 {
            t.filter.remove(["paths", "branches"][self.below(2)]);
        }
        t
    }

    /// Sets the filter to one of the lists, one time in three.
    fn list(&mut self, trigger: &mut Trigger, key: &str, from: &[&[&str]]) {
        if self.below(3) == 0 {
            let values = from[self.below(from.len())];
            trigger.filter.insert(key.into(), v_str_seq(values));
        }
    }
}

#[test]
fn merged_triggers_fire_exactly_when_declared() {
    // Several entries, reordered and repeated: the same set must be treated as the same filter.
    const PATHS: &[&[&str]] = &[&["a/**"], &["b/**"], &["a/**", "b/**"], &["b/**", "a/**", "b/**"], &["a/**", "!a/y"], &["a/**", "!a/y", "a/**"]];
    const REPOS: &[&[&str]] = &[&["o/a"], &["o/b"], &["o/a", "o/b"], &["o/b", "o/a"], &["o/a", "o/a"]];
    const LABELS: &[&[&str]] = &[&["bug"], &["docs"], &["bug", "docs"], &["docs", "bug"], &["bug", "bug"]];
    const WORKFLOWS: &[&[&str]] = &[&["ci"], &["lint"], &["ci", "lint"], &["lint", "ci"], &["ci", "ci"]];
    const BRANCHES: &[&[&str]] = &[&["main"], &["dev"], &["main", "dev"], &["dev", "main"], &["main", "main"]];
    const PUSH_BRANCHES: &[&[&str]] = &[&["main"], &["dev"], &["main", "dev"], &["dev", "main"], &["main", "main"], &["release/**", "!release/1"], &["release/**", "!release/1", "release/**"]];
    let events = events();
    let mut r = Random(1);
    let mut compiled_sets = 0;
    for set in 0..1000 {
        let kind = r.pick(&["push", "pull_request", "workflow_run"]);
        let mut previous: Option<Trigger> = None;
        let triggers: Vec<Trigger> = (0..1 + r.below(3))
            .map(|_| {
                let mut t = Trigger { provider: "github".into(), event: kind.into(), ..Default::default() };
                r.list(&mut t, "repos", REPOS);
                match kind {
                    "push" => {
                        r.list(&mut t, "branches", PUSH_BRANCHES);
                        r.list(&mut t, "paths", PATHS);
                    }
                    "pull_request" => {
                        t.event = r.pick(&["pull_request_opened", "pull_request_closed", "pull_request_merged"]).into();
                        r.list(&mut t, "paths", PATHS);
                        // Labels on "labeled" alone, so that no condition needs contains().
                        if r.below(3) == 0 {
                            t.event = "pull_request_labeled".into();
                            t.filter.insert("labels".into(), v_str_seq(LABELS[r.below(LABELS.len())]));
                        }
                    }
                    _ => {
                        t.event = "workflow_run_completed".into();
                        t.filter.insert("workflows".into(), v_str_seq(WORKFLOWS[r.below(WORKFLOWS.len())]));
                        r.list(&mut t, "branches", BRANCHES);
                    }
                }
                if let Some(p) = &previous
                    && r.below(2) == 0
                {
                    t = r.rewritten(p);
                }
                previous = Some(t.clone());
                t
            })
            .collect();
        // A lone label trigger becomes label_command, which gh-aw matches itself.
        if triggers.len() == 1 && triggers[0].event == "pull_request_labeled" {
            continue;
        }
        let automation = Automation { slug: "a".into(), triggers, ..Default::default() };
        let Ok(res) = compile_triggers(&automation, false, &[]) else {
            continue;
        };
        compiled_sets += 1;
        for e in &events {
            let want = automation.triggers.iter().any(|t| declared(t, e));
            assert_eq!(
                compiled(&res, e),
                want,
                "set {set} {:?}: {e:?}\non: {:?}\nif: {:?}",
                automation.triggers,
                res.on,
                res.if_expr
            );
        }
    }
    assert!(compiled_sets >= 300, "only {compiled_sets} sets compiled");
}
