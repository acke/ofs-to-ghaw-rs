use clap::{Parser, Subcommand};
use ofs_to_ghaw::{compiler, ofs};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

#[derive(Parser)]
#[command(
    name = "ofs-to-ghaw",
    version,
    about = "Compile Open Factory Spec (v0.2.0) definitions to GitHub Agentic Workflows (gh-aw)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Validate an Open Factory Spec (v0.2.0) directory
    Validate {
        /// Factory root directory (containing factory.yaml)
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Treat warnings as errors
        #[arg(long)]
        strict: bool,
    },
    /// Compile an Open Factory Spec (v0.2.0) directory to gh-aw .md workflows
    Compile {
        /// Factory root directory (containing factory.yaml)
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Output directory for generated .md workflows
        #[arg(long, default_value = ".github/workflows")]
        out: PathBuf,
        /// Fallback gh-aw engine (claude, codex, copilot, gemini, pi)
        #[arg(long, default_value = "claude")]
        default_engine: String,
        /// Guard pull_request workflows to same-repo PRs
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        fork_guard: bool,
        /// Also compile scorers/ to workflow_run evaluation workflows
        #[arg(long)]
        scorers: bool,
        /// Optional filename prefix for generated .md files
        #[arg(long, default_value = "")]
        prefix: String,
        /// Run 'gh aw compile' on generated workflows after writing
        #[arg(long)]
        gh_aw_compile: bool,
        /// Treat validation warnings as errors
        #[arg(long)]
        strict: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Commands::Validate { dir, strict } => {
            let bundle = match ofs::load(&dir) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("error: {e:#}");
                    return ExitCode::FAILURE;
                }
            };
            let issues = ofs::validate(&bundle);
            for iss in &issues {
                eprintln!("{iss}");
            }
            if ofs::has_errors(&issues) || (strict && !issues.is_empty()) {
                return ExitCode::FAILURE;
            }
            println!(
                "OK: {} (workers={}, automations={}, runners={}, skills={}, scorers={})",
                bundle.factory.name,
                bundle.workers.len(),
                bundle.automations.len(),
                bundle.runners.len(),
                bundle.skills.len(),
                bundle.scorers.len(),
            );
            ExitCode::SUCCESS
        }
        Commands::Compile {
            dir,
            out,
            default_engine,
            fork_guard,
            scorers,
            prefix,
            gh_aw_compile,
            strict,
        } => {
            let bundle = match ofs::load(&dir) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("error: {e:#}");
                    return ExitCode::FAILURE;
                }
            };
            let issues = ofs::validate(&bundle);
            for iss in &issues {
                eprintln!("{iss}");
            }
            if ofs::has_errors(&issues) || (strict && !issues.is_empty()) {
                return ExitCode::FAILURE;
            }

            let opts = compiler::Options {
                default_engine,
                fork_guard,
                include_scorers: scorers,
                prefix,
            };
            let res = match compiler::compile(&bundle, &opts) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("compile error: {e:#}");
                    return ExitCode::FAILURE;
                }
            };

            if let Err(e) = compiler::write_files(&out, &res.files) {
                eprintln!("write error: {e:#}");
                return ExitCode::FAILURE;
            }

            for d in &res.diagnostics {
                eprintln!("{d}");
            }
            for f in &res.files {
                println!("wrote {}", out.join(&f.rel_path).display());
            }
            if !res.skipped.is_empty() {
                println!("skipped {}:", res.skipped.len());
            }
            for s in &res.skipped {
                println!("  {}: {}", s.source, s.reason);
                // A workflow generated earlier keeps running on GitHub until it is deleted.
                let old = out.join(&s.rel_path);
                if old.exists() {
                    println!("    {} still exists; delete it and its .lock.yml to stop it running", old.display());
                }
            }

            if gh_aw_compile {
                let ids: Vec<String> = res
                    .files
                    .iter()
                    .filter(|f| f.rel_path.ends_with(".md") && !f.rel_path.contains('/'))
                    .map(|f| f.rel_path.trim_end_matches(".md").to_string())
                    .collect();
                if !ids.is_empty() {
                    let status = Command::new("gh")
                        .arg("aw")
                        .arg("compile")
                        .args(&ids)
                        .status();
                    match status {
                        Ok(s) if s.success() => {}
                        Ok(s) => {
                            eprintln!("gh aw compile exited with {s}");
                            return ExitCode::FAILURE;
                        }
                        Err(e) => {
                            eprintln!("failed to run gh aw compile: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                }
            }
            ExitCode::SUCCESS
        }
    }
}
