use crate::core::model::{LogLine, NormalizedLog};
use regex::Regex;
use std::sync::LazyLock;

static ANSI_RE: LazyLock<Regex> = LazyLock::new(|| {
    // Matches CSI sequences (\x1b[...), OSC sequences (\x1b]...(\x07|\x1b\)), and 2-char escapes
    Regex::new(r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])")
        .expect("valid ANSI regex")
});

static GH_TS_RE: LazyLock<Regex> = LazyLock::new(|| {
    // Matches `2026-12-26T11:30:01.1234567Z ` with optional GH job/step tab prefix (`build\tRun tests\t2026-...Z `)
    Regex::new(
        r"^(?:(?P<job>[^\t]+)\t(?P<step>[^\t]+)\t)?(?P<ts>\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z)\s?(?P<rest>.*)$",
    )
    .expect("valid GH timestamp regex")
});

static GH_GROUP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^##\[group\](.+)$").expect("valid group regex"));
static GH_ENDGROUP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^##\[endgroup\]").expect("valid endgroup regex"));
static GH_CMD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^##\[command\](.+)$").expect("valid command regex"));
static EXIT_CODE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:process completed with exit code|exited with(?: code)?|exit code:?|exit status|returned a non-zero code:?)\s+(\d+)")
        .expect("valid exit code regex")
});

pub fn normalize_input(input: &str) -> NormalizedLog {
    let mut lines = Vec::new();
    let mut current_step: Option<String> = None;
    let mut current_command: Option<String> = None;
    let mut has_gh_envelope = false;
    let mut steps_seen = Vec::new();
    let mut commands_seen = Vec::new();
    let mut detected_exit_code = None;
    let mut gh_marker_count = 0usize;

    // Split on `\n`; handle `\r` overwrites separately so spinner progress bars collapse cleanly.
    for (idx, chunk) in input.split('\n').enumerate() {
        let line_no = idx + 1;
        let without_trailing_cr = chunk.strip_suffix('\r').unwrap_or(chunk);
        let collapsed = collapse_carriage_returns(without_trailing_cr);
        let cleaned = strip_ansi(&collapsed);

        let mut timestamp = None;
        let mut step_from_prefix = None;
        let mut body = cleaned.clone();

        if let Some(caps) = GH_TS_RE.captures(&cleaned) {
            gh_marker_count += 1;
            timestamp = caps.name("ts").map(|m| m.as_str().to_string());
            if let Some(s) = caps.name("step") {
                let job = caps.name("job").map(|m| m.as_str().trim());
                let label = match job {
                    Some(j) if !j.is_empty() => format!("{j} / {}", s.as_str().trim()),
                    _ => s.as_str().trim().to_string(),
                };
                if !label.is_empty() {
                    step_from_prefix = Some(label);
                }
            }
            body = caps
                .name("rest")
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
        }

        if let Some(s) = step_from_prefix
            && current_step.as_deref() != Some(s.as_str())
        {
            if !steps_seen.contains(&s) {
                steps_seen.push(s.clone());
            }
            current_step = Some(s);
        }

        if let Some(caps) = GH_GROUP_RE.captures(&body) {
            gh_marker_count += 2;
            let name = caps[1].trim().to_string();
            if !name.is_empty() {
                if !steps_seen.contains(&name) {
                    steps_seen.push(name.clone());
                }
                current_step = Some(name);
            }
        } else if GH_ENDGROUP_RE.is_match(&body) {
            gh_marker_count += 2;
        } else if let Some(caps) = GH_CMD_RE.captures(&body) {
            gh_marker_count += 2;
            let cmd = caps[1].trim().to_string();
            if !cmd.is_empty() {
                commands_seen.push(cmd.clone());
                current_command = Some(cmd);
            }
        } else if body.starts_with("##[error]") || body.starts_with("##[warning]") {
            gh_marker_count += 2;
        }

        if let Some(caps) = EXIT_CODE_RE.captures(&body)
            && let Ok(code) = caps[1].parse::<i32>()
            && code != 0
        {
            detected_exit_code = Some(code);
        }

        lines.push(LogLine {
            line_no,
            text: body,
            raw: cleaned,
            timestamp,
            step: current_step.clone(),
            step_command: current_command.clone(),
            is_noise: false,
            highlight: None,
        });
    }

    // Trim a single trailing empty line produced by standard trailing `\n`
    if lines.last().is_some_and(|l| l.raw.is_empty()) && lines.len() > 1 {
        lines.pop();
    }

    if gh_marker_count >= 2 {
        has_gh_envelope = true;
    }

    let last_command = commands_seen.last().cloned();
    NormalizedLog {
        lines,
        has_gh_envelope,
        steps_seen,
        commands_seen,
        last_command,
        detected_exit_code,
    }
}

pub fn strip_ansi(s: &str) -> String {
    if !s.contains('\x1b') {
        return s.to_string();
    }
    ANSI_RE.replace_all(s, "").into_owned()
}

/// For progress bars/spinners that overwrite the same line with `\r`, keep the final non-empty segment.
fn collapse_carriage_returns(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    s.split('\r')
        .rev()
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or("")
        .to_string()
}
