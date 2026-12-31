use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "logcut",
    version,
    about = "Filter noisy build, test, and CI logs down to the actual error, with offline lookups and a TUI.",
    long_about = "logcut strips ANSI codes, timestamps, and boilerplate noise, detects the language or CI wrapper from TOML rules, groups duplicate errors, separates real failures from wrapper banners, and prints plain cards, compact lines, Markdown, JSON, or an interactive TUI."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Log file to analyze, or `-` for stdin (defaults to stdin when piped)
    #[arg(value_name = "INPUT")]
    pub input: Option<PathBuf>,

    #[command(flatten)]
    pub opts: AnalyzeOptions,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Run a command, capture combined stdout+stderr, analyze it, and preserve exit code
    Exec {
        #[command(flatten)]
        opts: AnalyzeOptions,

        /// Command and arguments to execute (place after `--`)
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        cmd: Vec<String>,
    },

    /// Fetch failed GitHub Actions logs via `gh` CLI and analyze them
    Gh {
        /// Optional GitHub Actions workflow run ID (defaults to latest failed run)
        run_id: Option<String>,

        /// Optional repository (`OWNER/REPO`) forwarded to `gh`
        #[arg(short = 'R', long)]
        repo: Option<String>,

        #[command(flatten)]
        opts: AnalyzeOptions,
    },

    /// Inspect, export, or validate the single-source TOML ruleset
    Rules {
        #[command(subcommand)]
        action: RulesAction,
    },
}

#[derive(Debug, Subcommand)]
pub enum RulesAction {
    /// List all loaded formats, priorities, rule counts, and hints
    List {
        /// Optional custom rules TOML file to merge/inspect
        #[arg(long, value_name = "PATH")]
        rules: Option<PathBuf>,
    },
    /// Show exact rule & upstream catalog counts across every ecosystem
    Stats {
        #[arg(long, value_name = "PATH")]
        catalog: Option<PathBuf>,
    },
    /// Look up any error/lint/SQLSTATE/errno/HTTP/exit code offline across the catalog
    Lookup {
        /// Code to look up (e.g. TS2322, E0382, F401, clippy::unwrap_used, 23505, ENOENT, EXIT_137)
        code: String,
        #[arg(long, value_name = "PATH")]
        catalog: Option<PathBuf>,
    },
    /// Search across all upstream diagnostic rules offline
    Search {
        /// Case-insensitive substring query (e.g. "borrow", "timeout", "unique", "unused")
        query: String,
        /// Maximum results to show (`0` = unlimited)
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
        #[arg(long, value_name = "PATH")]
        catalog: Option<PathBuf>,
    },
    /// Print the embedded single-source rules.toml to stdout
    Dump,
    /// Print one embedded per-language catalog TOML file (or list/concat all)
    DumpCatalog {
        /// Optional catalog file name or stem (e.g. `rust`, `typescript`, `c_cpp.toml`)
        name: Option<String>,
    },
    /// Validate a TOML rules file (syntax, regex compilation, capture groups)
    Validate {
        /// Path to the TOML rules file (validates built-in rules if omitted)
        path: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Args)]
pub struct AnalyzeOptions {
    /// Force log format instead of auto-detecting (`auto`, `rust`, `ts`, `python`, `go`, `docker`, `jvm`, `c_cpp`, `generic`, or custom ID/alias)
    #[arg(short, long, default_value = "auto", global = false)]
    pub format: String,

    /// Output mode (`auto` chooses TUI on interactive TTY when explicitly requested via `--tui`, plain otherwise)
    #[arg(short, long, value_enum, default_value_t = OutputMode::Auto)]
    pub output: OutputMode,

    /// Launch interactive Ratatui TUI (opens `/dev/tty` even when stdin is piped)
    #[arg(long, conflicts_with_all = ["plain", "md", "json", "compact"])]
    pub tui: bool,

    /// Emit detailed human-readable terminal report
    #[arg(long, conflicts_with_all = ["tui", "md", "json", "compact"])]
    pub plain: bool,

    /// One line per error
    #[arg(long, conflicts_with_all = ["tui", "plain", "md", "json"])]
    pub compact: bool,

    /// Emit Markdown report (ideal for `$GITHUB_STEP_SUMMARY` or PR comments)
    #[arg(long, conflicts_with_all = ["tui", "plain", "json", "compact"])]
    pub md: bool,

    /// Emit structured JSON report
    #[arg(long, conflicts_with_all = ["tui", "plain", "md", "compact"])]
    pub json: bool,

    /// Include warnings in non-TUI output
    #[arg(short, long)]
    pub warnings: bool,

    /// Include cascade/wrapper errors and warnings in non-TUI output
    #[arg(short, long)]
    pub all: bool,

    /// Disable fingerprint deduplication (show every occurrence separately)
    #[arg(long)]
    pub no_dedup: bool,

    /// Number of surrounding context lines captured per diagnostic
    #[arg(short = 'C', long, default_value_t = 2)]
    pub context: usize,

    /// Maximum number of diagnostics to display in non-TUI text outputs (`0` = unlimited)
    #[arg(short = 'n', long, default_value_t = 12)]
    pub max: usize,

    /// Custom TOML rules file (merged over built-in rules by format `id`)
    #[arg(long, value_name = "PATH", env = "LOGCUT_RULES")]
    pub rules: Option<PathBuf>,

    /// Custom TOML diagnostic code catalog overlay (merged over built-in rules/catalog/*.toml)
    #[arg(long, value_name = "PATH", env = "LOGCUT_CATALOG")]
    pub catalog: Option<PathBuf>,

    /// Replace built-in rules completely instead of merging `--rules`
    #[arg(long)]
    pub replace_rules: bool,

    /// Disable ANSI color styling in plain/compact output (also respects non-empty `NO_COLOR` env)
    #[arg(long)]
    pub no_color: bool,

    /// Exit with code 1 when any error or fatal diagnostic is detected
    #[arg(long)]
    pub fail_on_error: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputMode {
    Auto,
    Plain,
    Compact,
    Md,
    Json,
    Tui,
}

impl AnalyzeOptions {
    pub fn resolved_output(&self, stdout_is_tty: bool, has_tty: bool) -> OutputMode {
        if self.tui {
            return if has_tty {
                OutputMode::Tui
            } else {
                OutputMode::Plain
            };
        }
        if self.plain {
            return OutputMode::Plain;
        }
        if self.compact {
            return OutputMode::Compact;
        }
        if self.md {
            return OutputMode::Md;
        }
        if self.json {
            return OutputMode::Json;
        }
        match self.output {
            OutputMode::Tui if !has_tty => OutputMode::Plain,
            OutputMode::Auto => {
                // Default to fast plain report even on TTY for pipe/read ergonomics;
                // users invoke `--tui` (or `-o tui`) for the interactive dashboard.
                let _ = stdout_is_tty;
                OutputMode::Plain
            }
            other => other,
        }
    }

    pub fn dedup(&self) -> bool {
        !self.no_dedup
    }

    pub fn show_warnings(&self) -> bool {
        self.warnings || self.all
    }

    pub fn show_cascades(&self) -> bool {
        self.all
    }
}
