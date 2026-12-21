# ofs-to-ghaw-rs

Rust compiler from [Open Factory Spec (v0.2.0)](https://github.com/warpdotdev/open-factory-spec) to [GitHub Agentic Workflows (`gh-aw`)](https://github.github.com/gh-aw/).

## Contract

### CLI
- `ofs-to-ghaw validate [--strict] [factory-dir]` — loads an OFS v0.2.0 directory and validates structural and cross-file invariants.
- `ofs-to-ghaw compile [flags] [factory-dir]` — validates and emits `gh-aw` `.md` workflow files.
  - `--out DIR` (default `.github/workflows`)
  - `--default-engine ID` (default `claude`: `claude`, `codex`, `copilot`, `gemini`, `pi`)
  - `--fork-guard <true|false>` (default `true`)
  - `--scorers` — also compile `scorers/<slug>/scorer.md`
  - `--prefix STR` — filename prefix for generated `.md` files
  - `--gh-aw-compile` — chain `gh aw compile` on generated workflows
  - `--strict` — fail on validation warnings

### Layout
- `src/ofs.rs` — OFS v0.2.0 model, directory loader, §4 inheritance resolver, invariant validator.
- `src/compiler.rs` — triggers, engines, safe-outputs, MCP/network, blueprint, and scorer compiler.
- `src/main.rs` — CLI entry point (`clap`).
- `tests/integration.rs` — unit tests + real `gh aw compile` end-to-end test.
- `examples/acme-factory/` — complete OFS v0.2.0 example factory.
