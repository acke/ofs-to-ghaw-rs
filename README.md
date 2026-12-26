# ofs-to-ghaw-rs

Rust implementation of the [Open Factory Spec (v0.2.0)](https://github.com/warpdotdev/open-factory-spec) to [GitHub Agentic Workflows (`gh-aw`)](https://github.github.com/gh-aw/) compiler. (Go version: [acke/ofs-to-ghaw](https://github.com/acke/ofs-to-ghaw).)

## Install

```bash
cargo install --git https://github.com/acke/ofs-to-ghaw-rs
```

Or build from source:

```bash
cargo build --release
```

## Quickstart

```bash
# Validate an Open Factory Spec directory
ofs-to-ghaw validate ./examples/acme-factory

# Compile to .github/workflows/*.md (+ optional scorers and gh aw compile)
ofs-to-ghaw compile --out .github/workflows --scorers ./examples/acme-factory
ofs-to-ghaw compile --out .github/workflows --scorers --gh-aw-compile ./examples/acme-factory
```

## Choosing what to generate

A factory can hold automations that other tools run, so nothing is generated until you opt in:

```yaml
x-gh-aw:
  enabled: true
```

Set it on one automation or scorer, or in `factory.yaml` to include everything and `enabled: false` on the exceptions. Use `x-target: <name>` to record what runs an automation instead. `compile` lists everything it skipped:

```text
skipped 2:
  automation slack-digest: x-target: warp
  automation triage: no target. Set x-gh-aw.enabled: true to generate it, or x-target to name what runs it
```

## Blueprint stages and gates

By default one agent gets the whole blueprint as prompt text, and nothing enforces its gates. To run each stage as its own workflow, with real approvals:

```yaml
x-gh-aw:
  split-stages: true
```

Each stage then uses its own worker's model, skills and permissions. A gate becomes a GitHub Actions workflow that waits for approval before the next stage starts.

1. In Settings > Environments, create the environments that `compile` lists, such as `gate-plan-signoff`, and add required reviewers. The gate fails without them. Check that your GitHub plan has required reviewers for private repositories.
2. To approve, open the waiting run. Its summary shows what the stage reported. Your approval comment goes to the next stage. Rejecting stops the work.

A gate always asks, even if its `when` does not hold. It does not hold back what the stage itself produced, such as a comment or a draft pull request. See [`examples/gated-stages`](examples/gated-stages).

## Coverage

Supports `factory.yaml` (v0.2.0), `workers/` + worker-scoped `skills/` (OFS §4 inheritance & shadowing), `automations/`, `stages/` + `blueprint` (stages, transitions, human gates), `runners/`, `webhooks/`, `scorers/`, `mcpServers`, `networkPolicy`, `harness.auth`, and any `gh-aw` frontmatter key under `x-gh-aw:`. Settings that cannot be applied produce a warning.

Not supported, and an error: `extends` and `imports/` (the Go version resolves a local `extends` in `factory.yaml`), `hooks` on a generated automation, and `@every` schedules.

## Testing

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```

When `gh` and `github/gh-aw` are installed, `end_to_end_gh_aw_compile` runs real `gh aw compile` on all generated workflows from `examples/acme-factory`.

## License

MIT
