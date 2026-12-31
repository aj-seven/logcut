use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Warning,
    Error,
    Fatal,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Fatal => "fatal",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Warning => "WARN",
            Self::Error => "ERR ",
            Self::Fatal => "FATL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    RootCause,
    Secondary,
    Cascade,
    Warning,
}

impl Role {
    pub fn badge(self) -> &'static str {
        match self {
            Self::RootCause => "ROOT",
            Self::Secondary => "ERR ",
            Self::Cascade => "CASC",
            Self::Warning => "WARN",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceLocation {
    pub file: String,
    pub line: Option<usize>,
    pub col: Option<usize>,
}

impl SourceLocation {
    pub fn display(&self) -> String {
        match (self.line, self.col) {
            (Some(l), Some(c)) => format!("{}:{l}:{c}", self.file),
            (Some(l), None) => format!("{}:{l}", self.file),
            _ => self.file.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StackFrame {
    pub function: Option<String>,
    pub file: String,
    pub line: Option<usize>,
    pub col: Option<usize>,
    pub is_external: bool,
    pub is_root_frame: bool,
}

impl StackFrame {
    pub fn location(&self) -> String {
        match (self.line, self.col) {
            (Some(l), Some(c)) => format!("{}:{l}:{c}", self.file),
            (Some(l), None) => format!("{}:{l}", self.file),
            _ => self.file.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hint {
    pub id: String,
    pub category: String,
    pub summary: String,
    pub fix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextLine {
    pub line_no: usize,
    pub text: String,
    pub is_match: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub id: usize,
    pub format_id: String,
    pub rule_id: String,
    pub kind: String,
    pub severity: Severity,
    pub role: Role,
    pub score: i32,
    pub line_start: usize,
    pub line_end: usize,
    pub code: Option<String>,
    pub message: String,
    pub step: Option<String>,
    pub location: Option<SourceLocation>,
    pub test_name: Option<String>,
    pub symbol: Option<String>,
    pub notes: Vec<String>,
    pub stack_frames: Vec<StackFrame>,
    pub causal_reason: Option<String>,
    pub hint: Option<Hint>,
    pub repro_command: Option<String>,
    pub raw_block: Vec<String>,
    pub context_before: Vec<ContextLine>,
    pub context_after: Vec<ContextLine>,
    pub fingerprint: String,
    pub count: usize,
    pub occurrences: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailingTest {
    pub name: String,
    pub file: Option<String>,
    pub line_no: usize,
    pub step: Option<String>,
    pub repro_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormatScore {
    pub format_id: String,
    pub display_name: String,
    pub envelope: bool,
    pub score: u32,
    pub matched_signatures: Vec<String>,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RollupItem {
    pub label: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportStats {
    pub total_lines: usize,
    pub noise_lines: usize,
    pub content_lines: usize,
    pub raw_diagnostics: usize,
    pub unique_diagnostics: usize,
    pub root_causes: usize,
    pub secondary_errors: usize,
    pub cascades: usize,
    pub warnings: usize,
    pub emitted_lines: usize,
    pub reduction_pct: f64,
    pub has_gh_envelope: bool,
    pub catalog_entries: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub source_label: String,
    pub command: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u128>,
    pub detected_format: String,
    pub detected_format_name: String,
    pub envelope_format: Option<String>,
    pub format_scores: Vec<FormatScore>,
    pub root_cause_id: Option<usize>,
    pub repro_command: Option<String>,
    pub stats: ReportStats,
    pub diagnostics: Vec<Diagnostic>,
    pub dedup_diagnostics: Vec<Diagnostic>,
    pub failing_tests: Vec<FailingTest>,
    pub by_file: Vec<RollupItem>,
    pub by_category: Vec<RollupItem>,
    pub by_step: Vec<RollupItem>,
}

impl AnalysisReport {
    pub fn primary_root(&self) -> Option<&Diagnostic> {
        let id = self.root_cause_id?;
        self.diagnostics.iter().find(|d| d.id == id)
    }

    pub fn items(&self, dedup: bool) -> &[Diagnostic] {
        if dedup {
            &self.dedup_diagnostics
        } else {
            &self.diagnostics
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogLine {
    /// 1-indexed line number in the original input stream
    pub line_no: usize,
    /// Original line after ANSI + carriage-return cleanup (GH timestamp preserved only in `raw`)
    pub text: String,
    /// Original cleaned line including GH timestamp/prefix
    pub raw: String,
    /// GitHub Actions timestamp if present
    pub timestamp: Option<String>,
    /// Enclosing step/group label (e.g. from `##[group]Run cargo test`)
    pub step: Option<String>,
    /// Command executed in the enclosing step (from `##[command]`)
    pub step_command: Option<String>,
    /// Whether this line was classified as noise by global/format filters
    pub is_noise: bool,
    /// Highest diagnostic role assigned to this line (for Raw Log highlighting)
    pub highlight: Option<Role>,
}

#[derive(Debug, Clone)]
pub struct NormalizedLog {
    pub lines: Vec<LogLine>,
    pub has_gh_envelope: bool,
    pub steps_seen: Vec<String>,
    pub commands_seen: Vec<String>,
    pub last_command: Option<String>,
    pub detected_exit_code: Option<i32>,
}
