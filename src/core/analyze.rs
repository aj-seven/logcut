use crate::core::catalog::Catalog;
use crate::core::model::{
    AnalysisReport, ContextLine, Diagnostic, FailingTest, FormatScore, Hint, NormalizedLog,
    ReportStats, Role, RollupItem, Severity, SourceLocation, StackFrame,
};
use crate::core::rules::{CompiledDiagnosticRule, CompiledFormat, CompiledRuleSet, CompiledStack};
use anyhow::{Result, bail};
use regex::{Captures, Regex};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

static FP_HEX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"0x[0-9a-fA-F]+").expect("hex regex"));
static FP_UUID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
        .expect("uuid regex")
});
static FP_NUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d+\b").expect("num regex"));
static FP_WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("ws regex"));
static INLINE_LOC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?P<file>[A-Za-z0-9_./@\-]+\.(?:rs|ts|tsx|js|jsx|mjs|cjs|py|go|java|kt|c|cc|cpp|h|hpp|toml|ya?ml|json)):(?P<line>\d+)(?::(?P<col>\d+))?")
        .expect("inline location regex")
});
static CODE_PROBE_CLIPPY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"clippy::[a-z0-9_\-]+").expect("clippy probe regex"));
static CODE_PROBE_EXIT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:exit code[: ]+|exit status\s+)(\d{1,3})\b").expect("exit probe regex")
});
static CODE_PROBE_CURL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bCURLE_[A-Z0-9_]+\b").expect("curl probe regex"));
static CODE_PROBE_ERRNO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(E[A-Z]{2,}[A-Z0-9_]*)\b").expect("errno probe regex"));
static CODE_PROBE_SQLSTATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:SQLSTATE\s*\[?|error code[: ]+)([0-9A-Z]{5})\b")
        .expect("sqlstate probe regex")
});
static CODE_PROBE_HTTP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:HTTP/\d(?:\.\d)?\s+|status(?:\s+code)?[:= ]+)([45]\d{2})\b")
        .expect("http probe regex")
});
static CODE_PROBE_K8S_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(CrashLoopBackOff|ImagePullBackOff|ErrImagePull|OOMKilled|CreateContainerConfigError|CreateContainerError|ContainerCannotRun|FailedScheduling|Evicted)\b")
        .expect("k8s probe regex")
});
static CODE_PROBE_ANGULAR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(NG0?\d{3,4})\b").expect("angular probe regex"));
static CODE_PROBE_DJANGO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([a-z_]+\.[EW]\d{3})\b").expect("django probe regex"));
static CODE_PROBE_NEXT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"nextjs\.org/docs/messages/([a-z0-9\-]+)").expect("next probe regex")
});
static CODE_PROBE_REACT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Minified React error #(\d+)").expect("react probe regex"));

#[derive(Debug, Clone)]
pub struct AnalyzeConfig {
    pub source_label: String,
    pub forced_format: String,
    pub command: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u128>,
    pub context_lines: usize,
}

pub fn analyze(
    log: &mut NormalizedLog,
    rules: &CompiledRuleSet,
    catalog: &Catalog,
    cfg: &AnalyzeConfig,
) -> Result<AnalysisReport> {
    // 1. Score all rule packs (envelopes and inner toolchains separately)
    let (format_scores, envelope_fmt, selected_fmt) =
        select_formats(log, rules, &cfg.forced_format)?;

    // 2. Mark noise lines using global + envelope + selected format filters
    let mut noise_lines = 0usize;
    for line in &mut log.lines {
        let t = line.text.as_str();
        let is_noise = rules.global_noise.iter().any(|r| r.is_match(t))
            || envelope_fmt.is_some_and(|env| env.noise.iter().any(|r| r.is_match(t)))
            || selected_fmt.noise.iter().any(|r| r.is_match(t));
        line.is_noise = is_noise;
        if is_noise {
            noise_lines += 1;
        }
    }

    // 3. Extract failing tests across selected format
    let mut failing_tests = extract_failing_tests(log, selected_fmt);

    // 4. Build active rule pipeline: selected format rules + envelope annotation rules
    let mut diagnostics = extract_diagnostics(
        log,
        rules,
        catalog,
        selected_fmt,
        envelope_fmt,
        cfg.context_lines,
    );

    // 5. Pair failing test entries with panic blocks or repro hints
    pair_tests_with_diagnostics(&mut failing_tests, &mut diagnostics);

    // 6. Causal-chain analysis (e.g. Java `Caused by:` where deepest link is root cause)
    apply_causal_chains(&mut diagnostics, selected_fmt);

    // 7. Root-cause ranking & role classification
    let root_cause_id = classify_roles(&mut diagnostics);

    // 8. Attach highlight roles back onto NormalizedLog lines (powers TUI Raw Log tab)
    for d in &diagnostics {
        for idx in (d.line_start.saturating_sub(1))..d.line_end.min(log.lines.len()) {
            let line = &mut log.lines[idx];
            line.highlight = Some(merge_role(line.highlight, d.role));
        }
    }

    // 9. Deduplicate diagnostics by normalized fingerprint
    let dedup_diagnostics = deduplicate(&diagnostics);

    // 10. Determine top-level reproducible command
    let repro_command = choose_repro_command(&diagnostics, &failing_tests, log, selected_fmt);

    // 11. Compute rollups & stats
    let by_file = rollup_files(&diagnostics);
    let by_category = rollup_categories(&diagnostics);
    let by_step = rollup_steps(&diagnostics);

    let root_causes = diagnostics
        .iter()
        .filter(|d| d.role == Role::RootCause)
        .count();
    let secondary_errors = diagnostics
        .iter()
        .filter(|d| d.role == Role::Secondary)
        .count();
    let cascades = diagnostics
        .iter()
        .filter(|d| d.role == Role::Cascade)
        .count();
    let warnings = diagnostics
        .iter()
        .filter(|d| d.role == Role::Warning)
        .count();

    let total_lines = log.lines.len();
    let content_lines = total_lines.saturating_sub(noise_lines);
    let emitted_lines: usize = dedup_diagnostics
        .iter()
        .filter(|d| matches!(d.role, Role::RootCause | Role::Secondary))
        .map(|d| d.raw_block.len().min(6) + 1)
        .sum();
    let reduction_pct = if total_lines == 0 {
        0.0
    } else {
        (1.0 - (emitted_lines.min(total_lines) as f64 / total_lines as f64)) * 100.0
    };

    let stats = ReportStats {
        total_lines,
        noise_lines,
        content_lines,
        raw_diagnostics: diagnostics.len(),
        unique_diagnostics: dedup_diagnostics.len(),
        root_causes,
        secondary_errors,
        cascades,
        warnings,
        emitted_lines,
        reduction_pct,
        has_gh_envelope: envelope_fmt.is_some() || log.has_gh_envelope,
        catalog_entries: catalog.total_entries(),
    };

    Ok(AnalysisReport {
        source_label: cfg.source_label.clone(),
        command: cfg.command.clone().or_else(|| log.last_command.clone()),
        exit_code: cfg.exit_code.or(log.detected_exit_code),
        duration_ms: cfg.duration_ms,
        detected_format: selected_fmt.id.clone(),
        detected_format_name: selected_fmt.display_name.clone(),
        envelope_format: envelope_fmt.map(|e| e.display_name.clone()),
        format_scores,
        root_cause_id,
        repro_command,
        stats,
        diagnostics,
        dedup_diagnostics,
        failing_tests,
        by_file,
        by_category,
        by_step,
    })
}

fn select_formats<'a>(
    log: &NormalizedLog,
    rules: &'a CompiledRuleSet,
    forced: &str,
) -> Result<(
    Vec<FormatScore>,
    Option<&'a CompiledFormat>,
    &'a CompiledFormat,
)> {
    let sample_limit = 800usize;
    let mut scores = Vec::with_capacity(rules.formats.len());

    let mut best_env: Option<(u32, u32, &'a CompiledFormat)> = None;
    let mut best_inner: Option<(u32, u32, &'a CompiledFormat)> = None;

    for fmt in &rules.formats {
        let mut total = 0u32;
        let mut matched_sigs = Vec::new();
        for sig in &fmt.detect {
            let mut hits = 0u32;
            for line in log.lines.iter().take(sample_limit) {
                if sig.regex.is_match(&line.text) || sig.regex.is_match(&line.raw) {
                    hits += 1;
                    if hits >= 4 {
                        break;
                    }
                }
            }
            // Scan tail too so huge logs whose error sits at the end still auto-detect cleanly!
            if hits == 0 && log.lines.len() > sample_limit {
                for line in log.lines.iter().rev().take(sample_limit) {
                    if sig.regex.is_match(&line.text) || sig.regex.is_match(&line.raw) {
                        hits += 1;
                        if hits >= 4 {
                            break;
                        }
                    }
                }
            }
            if hits > 0 {
                // Diminishing returns so one repeated warning cannot beat strong unique signatures
                total += sig.weight * hits.min(3);
                matched_sigs.push(sig.raw.clone());
            }
        }

        if fmt.envelope {
            if total >= 10 && best_env.is_none_or(|(s, p, _)| (total, fmt.priority) > (s, p)) {
                best_env = Some((total, fmt.priority, fmt));
            }
        } else if total > 0 && best_inner.is_none_or(|(s, p, _)| (total, fmt.priority) > (s, p)) {
            best_inner = Some((total, fmt.priority, fmt));
        }

        scores.push(FormatScore {
            format_id: fmt.id.clone(),
            display_name: fmt.display_name.clone(),
            envelope: fmt.envelope,
            score: total,
            matched_signatures: matched_sigs,
            selected: false,
        });
    }

    let envelope_fmt = best_env.map(|(_, _, f)| f).or_else(|| {
        if log.has_gh_envelope {
            rules.find_format("github_actions")
        } else {
            None
        }
    });

    let selected_fmt = if forced.eq_ignore_ascii_case("auto") {
        best_inner
            .map(|(_, _, f)| f)
            .unwrap_or_else(|| rules.fallback_format())
    } else {
        match rules.find_format(forced) {
            Some(f) if f.envelope => {
                // Allow forcing `github_actions`, still pick best inner or generic
                best_inner
                    .map(|(_, _, inner)| inner)
                    .unwrap_or_else(|| rules.fallback_format())
            }
            Some(f) => f,
            None => {
                let ids: Vec<&str> = rules.formats.iter().map(|f| f.id.as_str()).collect();
                bail!(
                    "unknown format `{forced}` (available: auto, {})",
                    ids.join(", ")
                );
            }
        }
    };

    for s in &mut scores {
        s.selected =
            s.format_id == selected_fmt.id || envelope_fmt.is_some_and(|e| s.format_id == e.id);
    }
    scores.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.format_id.cmp(&b.format_id))
    });

    Ok((scores, envelope_fmt, selected_fmt))
}

fn extract_failing_tests(log: &NormalizedLog, fmt: &CompiledFormat) -> Vec<FailingTest> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in &log.lines {
        if line.is_noise {
            continue;
        }
        for tr in &fmt.tests {
            if let Some(caps) = tr.regex.captures(&line.text) {
                let name = caps
                    .name("test")
                    .or_else(|| caps.name("file"))
                    .map(|m| m.as_str().trim().to_string())
                    .unwrap_or_else(|| line.text.trim().to_string());
                if seen.insert(name.clone()) {
                    let file = caps.name("file").map(|m| m.as_str().to_string());
                    let repro = tr
                        .repro_template
                        .as_deref()
                        .map(|tpl| render_template(tpl, &tr.regex, &caps));
                    out.push(FailingTest {
                        name,
                        file,
                        line_no: line.line_no,
                        step: line.step.clone(),
                        repro_command: repro,
                    });
                }
                break;
            }
        }
    }
    out
}

fn extract_diagnostics(
    log: &NormalizedLog,
    rules: &CompiledRuleSet,
    catalog: &Catalog,
    fmt: &CompiledFormat,
    envelope: Option<&CompiledFormat>,
    context_lines: usize,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut idx = 0usize;
    let total = log.lines.len();
    let mut next_id = 1usize;

    while idx < total {
        let line = &log.lines[idx];
        let text = line.text.as_str();

        if line.is_noise || text.trim().is_empty() {
            idx += 1;
            continue;
        }

        // Explicit cascade markers are kept with low priority so users can still toggle them on.
        if let Some(reason) = find_cascade_reason(text, rules, fmt, envelope) {
            // Check if a diagnostic rule explicitly owns this line with richer parsing first
            let mut handled_by_rule = false;
            if let Some((rule, caps)) = match_first_rule(text, &fmt.rules)
                && !rule.is_cascade
            {
                // Still allow specific format rules only when it's not a wrapper banner
                if rule.kind != "ci" && rule.kind != "build" {
                    let _ = caps;
                    handled_by_rule = false;
                }
            }
            if !handled_by_rule {
                let d = build_cascade_diagnostic(
                    next_id,
                    log,
                    idx,
                    fmt.id.clone(),
                    reason,
                    context_lines,
                );
                next_id += 1;
                diagnostics.push(d);
                idx += 1;
                continue;
            }
        }

        // Evaluate primary format rules, then envelope rules (e.g. GH ##[error])
        let matched = match_first_rule(text, &fmt.rules)
            .map(|(r, c)| (fmt, r, c))
            .or_else(|| {
                envelope
                    .and_then(|env| match_first_rule(text, &env.rules).map(|(r, c)| (env, r, c)))
            })
            .or_else(|| {
                if fmt.id == "generic" {
                    None
                } else {
                    // Only borrow generic *fatal* (OOM/SIGSEGV/panic) when inner format misses it
                    let generic = rules.fallback_format();
                    generic.rules.first().and_then(|r| {
                        if r.severity == Severity::Fatal {
                            r.regex.captures(text).map(|c| (generic, r, c))
                        } else {
                            None
                        }
                    })
                }
            });

        let Some((owner_fmt, rule, caps)) = matched else {
            idx += 1;
            continue;
        };

        let diag = build_diagnostic(
            next_id,
            log,
            idx,
            owner_fmt,
            fmt,
            rules,
            catalog,
            rule,
            &caps,
            context_lines,
        );
        let advance = (diag.line_end - diag.line_start + 1).max(1);
        next_id += 1;
        diagnostics.push(diag);
        idx += advance;
    }

    diagnostics
}

fn match_first_rule<'a>(
    text: &'a str,
    rules: &'a [CompiledDiagnosticRule],
) -> Option<(&'a CompiledDiagnosticRule, Captures<'a>)> {
    for r in rules {
        if r.exclude_regex.as_ref().is_some_and(|ex| ex.is_match(text)) {
            continue;
        }
        if let Some(caps) = r.regex.captures(text) {
            return Some((r, caps));
        }
    }
    None
}

fn find_cascade_reason(
    text: &str,
    rules: &CompiledRuleSet,
    fmt: &CompiledFormat,
    envelope: Option<&CompiledFormat>,
) -> Option<String> {
    for c in &fmt.cascades {
        if c.regex.is_match(text) {
            return Some(c.reason.clone());
        }
    }
    if let Some(env) = envelope {
        for c in &env.cascades {
            if c.regex.is_match(text) {
                return Some(c.reason.clone());
            }
        }
    }
    for c in &rules.global_cascades {
        if c.regex.is_match(text) {
            return Some(c.reason.clone());
        }
    }
    None
}

fn build_cascade_diagnostic(
    id: usize,
    log: &NormalizedLog,
    idx: usize,
    format_id: String,
    reason: String,
    context_lines: usize,
) -> Diagnostic {
    let line = &log.lines[idx];
    let message = line.text.trim().to_string();
    let fp = fingerprint_of(&format_id, "cascade", None, &message);
    Diagnostic {
        id,
        format_id,
        rule_id: "cascade_marker".into(),
        kind: "cascade".into(),
        severity: Severity::Error,
        role: Role::Cascade,
        score: 10,
        line_start: line.line_no,
        line_end: line.line_no,
        code: None,
        message,
        step: line.step.clone(),
        location: None,
        test_name: None,
        symbol: None,
        notes: Vec::new(),
        stack_frames: Vec::new(),
        causal_reason: Some(reason),
        hint: None,
        repro_command: None,
        raw_block: vec![line.text.clone()],
        context_before: collect_before(log, idx, context_lines),
        context_after: collect_after(log, idx, context_lines),
        fingerprint: fp,
        count: 1,
        occurrences: vec![line.line_no],
    }
}

#[allow(clippy::too_many_arguments)]
fn build_diagnostic(
    id: usize,
    log: &NormalizedLog,
    start_idx: usize,
    owner_fmt: &CompiledFormat,
    primary_fmt: &CompiledFormat,
    rules: &CompiledRuleSet,
    catalog: &Catalog,
    rule: &CompiledDiagnosticRule,
    caps: &Captures<'_>,
    context_lines: usize,
) -> Diagnostic {
    let first = &log.lines[start_idx];

    let severity = caps
        .name("severity")
        .map(|m| parse_severity(m.as_str(), rule.severity))
        .unwrap_or(rule.severity);

    let code = caps
        .name("code")
        .or_else(|| caps.name("code2"))
        .map(|m| m.as_str().trim().to_string());
    let test_name = caps.name("test").map(|m| m.as_str().trim().to_string());
    let symbol = caps.name("symbol").map(|m| m.as_str().trim().to_string());

    let mut message = caps
        .name("message")
        .map(|m| m.as_str().trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            symbol
                .as_ref()
                .map(|sym| format!("undefined reference to `{sym}`"))
        })
        .or_else(|| {
            if rule.id == "rust_panic" {
                None
            } else {
                test_name.as_ref().map(|t| format!("test failed: {t}"))
            }
        })
        .unwrap_or_else(|| first.text.trim().to_string());

    let mut location = extract_location_from_caps(caps);

    // Collect multi-line continuation block
    let mut final_code_override: Option<String> = None;
    let mut raw_block = vec![first.text.clone()];
    let mut notes = Vec::new();
    let mut end_idx = start_idx;
    let max_end = (start_idx + rule.max_continuation).min(log.lines.len().saturating_sub(1));

    let mut cur = start_idx + 1;
    let mut blank_streak = 0usize;
    while cur <= max_end {
        let cand = &log.lines[cur];
        let ctext = cand.text.as_str();

        // Stop before another top-level non-continuation rule or cascade summary if no continuation regex matches
        let matches_cont = rule
            .continuation_regexes
            .iter()
            .any(|re| re.is_match(ctext));
        let matches_loc = rule
            .location_regex
            .as_ref()
            .is_some_and(|re| re.is_match(ctext));
        let matches_note = rule
            .note_regex
            .as_ref()
            .is_some_and(|re| re.is_match(ctext));

        if ctext.trim().is_empty() {
            blank_streak += 1;
            if blank_streak > 1 || (!matches_cont && rule.continuation_regexes.is_empty()) {
                break;
            }
            // Keep a single blank line only for panic blocks that explicitly include `^\s*$`
            if matches_cont {
                raw_block.push(cand.text.clone());
                end_idx = cur;
                cur += 1;
                continue;
            }
            break;
        }
        blank_streak = 0;

        // If this rule declares an `end_pattern` (e.g. Python traceback terminating exception line),
        // consume it as the closing line and extract refined code/message before stopping.
        if let Some(end_re) = &rule.end_regex
            && let Some(ec) = end_re.captures(ctext)
        {
            raw_block.push(cand.text.clone());
            end_idx = cur;
            if let Some(c) = ec.name("code") {
                let cs = c.as_str().trim();
                if !cs.is_empty() {
                    final_code_override = Some(cs.to_string());
                }
            }
            if let Some(m) = ec.name("message") {
                let ms = m.as_str().trim();
                if !ms.is_empty() {
                    message = if let Some(cs) = final_code_override.as_deref() {
                        format!("{cs}: {ms}")
                    } else {
                        ms.to_string()
                    };
                }
            }
            break;
        }

        // Avoid swallowing a brand-new diagnostic heading (e.g. next `error[E...]` or `Caused by:`)
        if cur > start_idx
            && (is_new_diagnostic_boundary(ctext, owner_fmt)
                || find_cascade_reason(ctext, rules, primary_fmt, None).is_some())
        {
            break;
        }

        if matches_cont || matches_loc || matches_note {
            raw_block.push(cand.text.clone());
            end_idx = cur;

            if location.is_none()
                && let Some(lr) = &rule.location_regex
                && let Some(lc) = lr.captures(ctext)
            {
                location = extract_location_from_caps(&lc);
            }
            if let Some(nr) = &rule.note_regex
                && let Some(nc) = nr.captures(ctext)
                && let Some(m) = nc.name("note")
            {
                let note = m.as_str().trim().to_string();
                if !note.is_empty() && notes.len() < 6 {
                    notes.push(note);
                }
            }
            cur += 1;
        } else {
            break;
        }
    }

    // Rust 1.73+ panics print the actual panic payload on the line right after `panicked at file:line:col:`.
    if rule.id == "rust_panic"
        && let Some(payload) = raw_block.get(1)
        && !payload.trim().is_empty()
    {
        message = payload.trim().to_string();
    }

    let final_code = final_code_override.or(code);

    // Fill in file:line from the block if the rule header didn't have one; prefer app code over vendor paths.
    if location.is_none() {
        let mut fallback: Option<SourceLocation> = None;
        for bl in &raw_block {
            if let Some(lr) = &rule.location_regex
                && let Some(lc) = lr.captures(bl)
            {
                location = extract_location_from_caps(&lc);
                break;
            }
            if let Some(lc) = INLINE_LOC_RE.captures(bl)
                && let Some(cand) = extract_location_from_caps(&lc)
            {
                let is_ext =
                    owner_fmt.stack.as_ref().is_some_and(|s| {
                        s.external_regexes.iter().any(|re| re.is_match(&cand.file))
                    }) || cand.file.contains("node_modules/");
                if !is_ext {
                    location = Some(cand);
                    break;
                }
                if fallback.is_none() {
                    fallback = Some(cand);
                }
            }
        }
        if location.is_none() {
            location = fallback;
        }
    }

    // Extract & classify stack frames using format's stack spec
    let stack_frames = owner_fmt
        .stack
        .as_ref()
        .map(|spec| extract_stack_frames(&raw_block, spec))
        .unwrap_or_default();

    // If location is still missing (e.g., Python traceback or JS crash), promote root user stack frame
    if location.is_none()
        && let Some(root_frame) = stack_frames.iter().find(|f| f.is_root_frame)
    {
        location = Some(SourceLocation {
            file: root_frame.file.clone(),
            line: root_frame.line,
            col: root_frame.col,
        });
    }

    // Build haystack for deterministic hint matching (handcrafted hints -> O(log n) catalog -> RegexSet fallback)
    let haystack = raw_block.join("\n");
    let hint = find_hint(
        owner_fmt,
        primary_fmt,
        rules,
        catalog,
        final_code.as_deref(),
        &haystack,
    );

    // Derive repro command from matching test or format repro_hints
    let mut repro_command = None;
    for tr in &primary_fmt.tests {
        if let Some(tc) = tr.regex.captures(&first.text)
            && let Some(tpl) = &tr.repro_template
        {
            repro_command = Some(render_template(tpl, &tr.regex, &tc));
            break;
        }
    }
    if repro_command.is_none() {
        for rh in &primary_fmt.repro_hints {
            if let Some(rc) = rh.regex.captures(&haystack) {
                repro_command = Some(render_template(&rh.template, &rh.regex, &rc));
                break;
            }
        }
    }

    let role = if rule.is_cascade {
        Role::Cascade
    } else if severity == Severity::Warning {
        Role::Warning
    } else {
        Role::Secondary
    };

    let fp = fingerprint_of(&owner_fmt.id, &rule.id, final_code.as_deref(), &message);
    let score = if rule.is_cascade {
        rule.score.min(30)
    } else {
        rule.score
    };

    Diagnostic {
        id,
        format_id: owner_fmt.id.clone(),
        rule_id: rule.id.clone(),
        kind: rule.kind.clone(),
        severity,
        role,
        score,
        line_start: first.line_no,
        line_end: log.lines[end_idx].line_no,
        code: final_code,
        message,
        step: first.step.clone(),
        location,
        test_name,
        symbol,
        notes,
        stack_frames,
        causal_reason: if rule.is_cascade {
            Some("Rule marked this diagnostic as a downstream wrapper/cascade failure".into())
        } else {
            None
        },
        hint,
        repro_command,
        raw_block,
        context_before: collect_before(log, start_idx, context_lines),
        context_after: collect_after(log, end_idx, context_lines),
        fingerprint: fp,
        count: 1,
        occurrences: vec![first.line_no],
    }
}

fn is_new_diagnostic_boundary(text: &str, fmt: &CompiledFormat) -> bool {
    for r in &fmt.rules {
        if r.regex.is_match(text) {
            return true;
        }
    }
    if let Some(cc) = &fmt.causal_chain
        && cc.enabled
        && cc.link_regex.is_match(text)
    {
        return true;
    }
    false
}

fn extract_stack_frames(raw_block: &[String], spec: &CompiledStack) -> Vec<StackFrame> {
    let mut frames = Vec::new();
    let mut pending_fn: Option<String> = None;
    let mut in_stack = false;

    for line in raw_block {
        if spec.header_regex.is_match(line) {
            in_stack = true;
        }
        if let Some(fn_re) = &spec.fn_regex
            && let Some(fc) = fn_re.captures(line)
            && let Some(m) = fc.name("fn")
        {
            pending_fn = Some(m.as_str().trim().to_string());
        }
        if let Some(caps) = spec.frame_regex.captures(line) {
            in_stack = true;
            let file = caps
                .name("file")
                .map(|m| m.as_str().trim().to_string())
                .unwrap_or_default();
            if file.is_empty() {
                continue;
            }
            let function = caps
                .name("fn")
                .map(|m| m.as_str().trim().to_string())
                .or_else(|| pending_fn.take());
            let line_no = caps.name("line").and_then(|m| m.as_str().parse().ok());
            let col = caps.name("col").and_then(|m| m.as_str().parse().ok());
            let is_external = spec.external_regexes.iter().any(|re| {
                re.is_match(&file) || function.as_deref().is_some_and(|f| re.is_match(f))
            });
            frames.push(StackFrame {
                function,
                file,
                line: line_no,
                col,
                is_external,
                is_root_frame: false,
            });
        } else if !in_stack {
            pending_fn = None;
        }
    }

    if !frames.is_empty() {
        let pick_idx = if spec.innermost_is_root {
            frames
                .iter()
                .rposition(|f| !f.is_external)
                .unwrap_or(frames.len() - 1)
        } else {
            frames.iter().position(|f| !f.is_external).unwrap_or(0)
        };
        frames[pick_idx].is_root_frame = true;
    }

    frames
}

fn pair_tests_with_diagnostics(tests: &mut [FailingTest], diags: &mut [Diagnostic]) {
    for test in tests.iter_mut() {
        // Attach exact repro command to any matching panic/test diagnostic
        for d in diags.iter_mut() {
            let matches_name = d.test_name.as_deref() == Some(test.name.as_str())
                || d.message.contains(&test.name);
            if matches_name && d.repro_command.is_none() {
                d.repro_command = test.repro_command.clone();
            }
            if matches_name && test.file.is_none() && d.location.is_some() {
                test.file = d.location.as_ref().map(|l| l.file.clone());
            }
        }
    }
}

fn apply_causal_chains(diags: &mut [Diagnostic], fmt: &CompiledFormat) {
    let Some(cc) = &fmt.causal_chain else {
        return;
    };
    if !cc.enabled || !cc.tail_is_root || diags.is_empty() {
        return;
    }

    // Group adjacent diagnostics linked by `Caused by:` (within 40 lines of each other)
    let mut i = 0;
    while i < diags.len() {
        if diags[i].rule_id == "jvm_exception"
            || cc
                .link_regex
                .is_match(diags[i].raw_block.first().map(String::as_str).unwrap_or(""))
        {
            let mut chain = vec![i];
            let mut j = i + 1;
            while j < diags.len() {
                let first_line = diags[j].raw_block.first().map(String::as_str).unwrap_or("");
                let gap = diags[j]
                    .line_start
                    .saturating_sub(diags[*chain.last().unwrap()].line_end);
                if gap <= 45 && cc.link_regex.is_match(first_line) {
                    chain.push(j);
                    j += 1;
                } else {
                    break;
                }
            }
            if chain.len() > 1 {
                let tail_idx = *chain.last().unwrap();
                for &idx in &chain[..chain.len() - 1] {
                    diags[idx].role = Role::Cascade;
                    diags[idx].score = diags[idx].score.min(45);
                    diags[idx].causal_reason = Some(format!(
                        "Wrapper exception; deeper root cause is at line {}",
                        diags[tail_idx].line_start
                    ));
                }
                diags[tail_idx].score += 18;
                diags[tail_idx].causal_reason = Some(format!(
                    "Deepest `Caused by:` root in a {}-exception causal chain",
                    chain.len()
                ));
                i = j;
                continue;
            }
        }
        i += 1;
    }
}

fn classify_roles(diags: &mut [Diagnostic]) -> Option<usize> {
    if diags.is_empty() {
        return None;
    }

    // Pick highest-scoring non-cascade error/fatal; break ties chronologically (first error wins!)
    let best_idx = diags
        .iter()
        .enumerate()
        .filter(|(_, d)| d.severity >= Severity::Error && d.role != Role::Cascade)
        .max_by(|(_, a), (_, b)| {
            a.score
                .cmp(&b.score)
                .then_with(|| a.severity.cmp(&b.severity))
                // Earlier line gets priority when scores tie (root precedes fallout!)
                .then_with(|| b.line_start.cmp(&a.line_start))
        })
        .map(|(idx, _)| idx);

    if let Some(root_i) = best_idx {
        diags[root_i].role = Role::RootCause;
        if diags[root_i].causal_reason.is_none() {
            diags[root_i].causal_reason = Some(format!(
                "Highest-priority {} error (score {}, line {})",
                diags[root_i].kind, diags[root_i].score, diags[root_i].line_start
            ));
        }
        return Some(diags[root_i].id);
    }

    // Fallback: promote first cascade if nothing else was found
    let fallback_idx = diags.iter().position(|d| d.severity >= Severity::Error);
    if let Some(idx) = fallback_idx {
        diags[idx].role = Role::RootCause;
        return Some(diags[idx].id);
    }
    None
}

fn deduplicate(diags: &[Diagnostic]) -> Vec<Diagnostic> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, Diagnostic> = HashMap::new();

    for d in diags {
        if let Some(existing) = map.get_mut(&d.fingerprint) {
            existing.count += 1;
            existing.occurrences.push(d.line_start);
            if d.role == Role::RootCause {
                existing.role = Role::RootCause;
                existing.score = d.score;
                existing.causal_reason = d.causal_reason.clone();
            } else if existing.role == Role::Cascade && d.role == Role::Secondary {
                existing.role = Role::Secondary;
            }
            if existing.location.is_none() && d.location.is_some() {
                existing.location = d.location.clone();
            }
            if existing.hint.is_none() && d.hint.is_some() {
                existing.hint = d.hint.clone();
            }
        } else {
            order.push(d.fingerprint.clone());
            map.insert(d.fingerprint.clone(), d.clone());
        }
    }

    order.into_iter().filter_map(|k| map.remove(&k)).collect()
}

fn find_hint(
    owner_fmt: &CompiledFormat,
    primary_fmt: &CompiledFormat,
    rules: &CompiledRuleSet,
    catalog: &Catalog,
    code: Option<&str>,
    haystack: &str,
) -> Option<Hint> {
    // 1. Handcrafted format-specific rules (highest quality tailored fix text)
    for h in &owner_fmt.hints {
        if h.matches(code, haystack) {
            return Some(h.to_hint());
        }
    }
    if primary_fmt.id != owner_fmt.id {
        for h in &primary_fmt.hints {
            if h.matches(code, haystack) {
                return Some(h.to_hint());
            }
        }
    }

    // 2. O(log n) lookup in the 11,000+ static upstream diagnostic catalog (plus user `--catalog` overrides)
    if let Some(c) = code
        && let Some(m) = catalog
            .lookup(&owner_fmt.id, c)
            .or_else(|| catalog.lookup(&primary_fmt.id, c))
    {
        return Some(m.to_hint());
    }

    // 3. Probe common structured codes embedded in the raw block (Clippy, SQLSTATE, CURLE_*, K8s, HTTP, EXIT, errno)
    for probe in extract_embedded_codes(haystack) {
        if let Some(m) = catalog
            .lookup(&owner_fmt.id, &probe)
            .or_else(|| catalog.lookup(&primary_fmt.id, &probe))
        {
            return Some(m.to_hint());
        }
    }

    // 4. Single-pass RegexSet check over global cross-ecosystem pattern hints
    if let Some(first_pat_idx) = rules.global_hints_set.matches(haystack).iter().next() {
        let hint_idx = rules.global_hints_set_map[first_pat_idx];
        return Some(rules.global_hints[hint_idx].to_hint());
    }

    // Also allow global code-only hints if any exist
    if let Some(c) = code {
        for h in &rules.global_hints {
            if h.code_regex.as_ref().is_some_and(|cr| cr.is_match(c)) {
                return Some(h.to_hint());
            }
        }
    }
    None
}

fn extract_embedded_codes(haystack: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(m) = CODE_PROBE_CLIPPY_RE.find(haystack) {
        out.push(m.as_str().to_string());
    }
    if let Some(c) = CODE_PROBE_REACT_RE.captures(haystack) {
        out.push(format!("REACT_{}", &c[1]));
    }
    if let Some(c) = CODE_PROBE_NEXT_RE.captures(haystack) {
        out.push(format!("next:{}", &c[1]));
    }
    if let Some(m) = CODE_PROBE_ANGULAR_RE.find(haystack) {
        out.push(m.as_str().to_string());
    }
    if let Some(m) = CODE_PROBE_DJANGO_RE.find(haystack) {
        out.push(m.as_str().to_string());
    }
    if let Some(m) = CODE_PROBE_K8S_RE.find(haystack) {
        out.push(m.as_str().to_string());
    }
    if let Some(c) = CODE_PROBE_SQLSTATE_RE.captures(haystack) {
        out.push(c[1].to_ascii_uppercase());
    }
    if let Some(m) = CODE_PROBE_CURL_RE.find(haystack) {
        out.push(m.as_str().to_string());
    }
    if let Some(c) = CODE_PROBE_HTTP_RE.captures(haystack) {
        out.push(format!("HTTP_{}", &c[1]));
    }
    if let Some(c) = CODE_PROBE_EXIT_RE.captures(haystack) {
        out.push(format!("EXIT_{}", &c[1]));
    }
    for m in CODE_PROBE_ERRNO_RE.find_iter(haystack).take(4) {
        out.push(m.as_str().to_string());
    }
    out
}

fn choose_repro_command(
    diags: &[Diagnostic],
    tests: &[FailingTest],
    log: &NormalizedLog,
    fmt: &CompiledFormat,
) -> Option<String> {
    if let Some(root) = diags.iter().find(|d| d.role == Role::RootCause)
        && root.repro_command.is_some()
    {
        return root.repro_command.clone();
    }
    if let Some(t) = tests.first()
        && t.repro_command.is_some()
    {
        return t.repro_command.clone();
    }
    for d in diags {
        if d.repro_command.is_some() {
            return d.repro_command.clone();
        }
    }
    for rh in &fmt.repro_hints {
        for line in &log.lines {
            if let Some(caps) = rh.regex.captures(&line.text) {
                return Some(render_template(&rh.template, &rh.regex, &caps));
            }
        }
    }
    log.last_command.clone()
}

fn rollup_files(diags: &[Diagnostic]) -> Vec<RollupItem> {
    let mut map: BTreeMap<String, usize> = BTreeMap::new();
    for d in diags {
        if d.role == Role::Cascade || d.role == Role::Warning {
            continue;
        }
        if let Some(loc) = &d.location {
            *map.entry(loc.file.clone()).or_default() += 1;
        }
    }
    sorted_rollup(map)
}

fn rollup_categories(diags: &[Diagnostic]) -> Vec<RollupItem> {
    let mut map: BTreeMap<String, usize> = BTreeMap::new();
    for d in diags {
        if d.role == Role::Cascade {
            continue;
        }
        let cat = d
            .hint
            .as_ref()
            .map(|h| h.category.clone())
            .unwrap_or_else(|| d.kind.clone());
        *map.entry(cat).or_default() += 1;
    }
    sorted_rollup(map)
}

fn rollup_steps(diags: &[Diagnostic]) -> Vec<RollupItem> {
    let mut map: BTreeMap<String, usize> = BTreeMap::new();
    for d in diags {
        if d.role == Role::Cascade || d.role == Role::Warning {
            continue;
        }
        if let Some(step) = &d.step {
            *map.entry(step.clone()).or_default() += 1;
        }
    }
    sorted_rollup(map)
}

fn sorted_rollup(map: BTreeMap<String, usize>) -> Vec<RollupItem> {
    let mut items: Vec<RollupItem> = map
        .into_iter()
        .map(|(label, count)| RollupItem { label, count })
        .collect();
    items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    items
}

fn collect_before(log: &NormalizedLog, idx: usize, n: usize) -> Vec<ContextLine> {
    if n == 0 || idx == 0 {
        return Vec::new();
    }
    let start = idx.saturating_sub(n);
    log.lines[start..idx]
        .iter()
        .map(|l| ContextLine {
            line_no: l.line_no,
            text: l.text.clone(),
            is_match: false,
        })
        .collect()
}

fn collect_after(log: &NormalizedLog, end_idx: usize, n: usize) -> Vec<ContextLine> {
    if n == 0 || end_idx + 1 >= log.lines.len() {
        return Vec::new();
    }
    let end = (end_idx + 1 + n).min(log.lines.len());
    log.lines[end_idx + 1..end]
        .iter()
        .map(|l| ContextLine {
            line_no: l.line_no,
            text: l.text.clone(),
            is_match: false,
        })
        .collect()
}

fn extract_location_from_caps(caps: &Captures<'_>) -> Option<SourceLocation> {
    let file = caps.name("file")?.as_str().trim().to_string();
    if file.is_empty() {
        return None;
    }
    let line = caps
        .name("line")
        .or_else(|| caps.name("line2"))
        .and_then(|m| m.as_str().parse::<usize>().ok());
    let col = caps
        .name("col")
        .or_else(|| caps.name("col2"))
        .and_then(|m| m.as_str().parse::<usize>().ok());
    Some(SourceLocation { file, line, col })
}

fn parse_severity(s: &str, default: Severity) -> Severity {
    match s.trim().to_ascii_lowercase().as_str() {
        "fatal" | "fatal error" | "panic" | "critical" => Severity::Fatal,
        "error" | "err" => Severity::Error,
        "warning" | "warn" | "note" => Severity::Warning,
        _ => default,
    }
}

fn render_template(template: &str, re: &Regex, caps: &Captures<'_>) -> String {
    let mut out = template.to_string();
    for name in re.capture_names().flatten() {
        if let Some(m) = caps.name(name) {
            out = out.replace(&format!("{{{name}}}"), m.as_str().trim());
        }
    }
    out
}

fn fingerprint_of(format_id: &str, rule_id: &str, code: Option<&str>, message: &str) -> String {
    let norm = FP_UUID_RE.replace_all(message, "<uuid>");
    let norm = FP_HEX_RE.replace_all(&norm, "<hex>");
    let norm = FP_NUM_RE.replace_all(&norm, "<n>");
    let norm = FP_WS_RE.replace_all(norm.trim(), " ").to_lowercase();
    // FNV-1a 64-bit hash (deterministic across Rust versions & platforms, zero extra deps)
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in format!("{format_id}|{rule_id}|{}|{norm}", code.unwrap_or("")).bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn merge_role(existing: Option<Role>, incoming: Role) -> Role {
    fn rank(r: Role) -> u8 {
        match r {
            Role::Warning => 1,
            Role::Cascade => 2,
            Role::Secondary => 3,
            Role::RootCause => 4,
        }
    }
    match existing {
        Some(prev) if rank(prev) >= rank(incoming) => prev,
        _ => incoming,
    }
}
