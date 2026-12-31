use crate::core::model::{AnalysisReport, Diagnostic, Role, Severity};
use crate::io::boxfmt::{
    Ansi, BoxFmt, terminal_width, truncate_plain, wrap_plain, wrap_preserve_indent,
};
use anyhow::{Context, Result};
use std::fmt::Write as _;

pub struct RenderConfig {
    pub color: bool,
    pub dedup: bool,
    pub show_warnings: bool,
    pub show_cascades: bool,
    pub max_items: usize,
}

/// Shared diagnostic filter used across ALL non-TUI renderers (single source of truth).
pub fn select_visible<'a>(report: &'a AnalysisReport, cfg: &RenderConfig) -> Vec<&'a Diagnostic> {
    let mut items: Vec<&Diagnostic> = report
        .items(cfg.dedup)
        .iter()
        .filter(|d| match d.role {
            Role::RootCause | Role::Secondary => true,
            Role::Cascade => cfg.show_cascades,
            Role::Warning => cfg.show_warnings,
        })
        .collect();

    items.sort_by(|a, b| {
        let ra = (a.role != Role::RootCause) as u8;
        let rb = (b.role != Role::RootCause) as u8;
        ra.cmp(&rb)
            .then_with(|| role_priority(a.role).cmp(&role_priority(b.role)))
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| a.line_start.cmp(&b.line_start))
    });

    if cfg.max_items > 0 && items.len() > cfg.max_items {
        items.truncate(cfg.max_items);
    }
    items
}

fn role_priority(role: Role) -> u8 {
    match role {
        Role::RootCause => 0,
        Role::Secondary => 1,
        Role::Cascade => 2,
        Role::Warning => 3,
    }
}

fn role_badge(ansi: &Ansi, role: Role) -> String {
    match role {
        Role::RootCause => ansi.paint(Ansi::ROOT_BADGE, " ROOT "),
        Role::Secondary => ansi.paint(Ansi::ERR_BADGE, " ERR  "),
        Role::Cascade => ansi.paint(Ansi::CASC_BADGE, " CASC "),
        Role::Warning => ansi.paint(Ansi::WARN_BADGE, " WARN "),
    }
}

fn role_border(role: Role) -> &'static str {
    match role {
        Role::RootCause => Ansi::BORDER_ROOT,
        Role::Secondary => Ansi::BORDER_ERR,
        Role::Cascade => Ansi::BORDER_CASC,
        Role::Warning => Ansi::BORDER_WARN,
    }
}

pub fn render_plain(report: &AnalysisReport, cfg: &RenderConfig) -> String {
    let bf = BoxFmt::new(cfg.color, terminal_width());
    let a = &bf.ansi;
    let mut out = String::new();

    // Top summary card separated visually from shell prompts.
    let fmt_label = match &report.envelope_format {
        Some(env) => format!("{env} -> {}", report.detected_format_name),
        None => report.detected_format_name.clone(),
    };
    let right_meta = format!(
        "{} -> {} lines ({:.1}% cut)",
        report.stats.total_lines, report.stats.emitted_lines, report.stats.reduction_pct
    );

    let _ = writeln!(
        out,
        "\n{}",
        bf.card_top(
            &format!(
                "{}  {}",
                a.paint(Ansi::BOLD, "logcut"),
                a.paint(Ansi::ACCENT, &fmt_label)
            ),
            &a.paint(Ansi::MUTED, &right_meta),
            Ansi::BORDER_ACCENT,
        )
    );

    let mut counts = format!(
        "{} {}   {} {}   {} {}   {} {}   {} {}/{}",
        a.paint(Ansi::ROOT_TEXT, "ROOT"),
        report.stats.root_causes,
        a.paint(Ansi::BORDER_ERR, "ERR"),
        report.stats.secondary_errors,
        a.paint(Ansi::CASC, "CASC"),
        report.stats.cascades,
        a.paint(Ansi::WARN, "WARN"),
        report.stats.warnings,
        a.paint(Ansi::MUTED, "unique"),
        report.stats.unique_diagnostics,
        report.stats.raw_diagnostics,
    );
    if let Some(c) = report.exit_code {
        let code_color = if c == 0 { Ansi::OK } else { Ansi::ROOT_TEXT };
        counts.push_str(&format!("   {}", a.paint(code_color, &format!("exit {c}"))));
    }
    if let Some(ms) = report.duration_ms {
        counts.push_str(&format!("   {}", a.paint(Ansi::MUTED, &format!("{ms}ms"))));
    }
    let _ = writeln!(out, "{}", bf.card_row(&counts, Ansi::BORDER_ACCENT));
    let src_max = bf.inner_width().saturating_sub(8);
    let _ = writeln!(
        out,
        "{}",
        bf.card_row(
            &format!(
                "{}  {}",
                a.paint(Ansi::MUTED, "source"),
                a.paint(Ansi::TEXT, &truncate_plain(&report.source_label, src_max))
            ),
            Ansi::BORDER_ACCENT,
        )
    );
    let _ = writeln!(out, "{}", bf.card_bottom(Ansi::BORDER_ACCENT));

    let visible = select_visible(report, cfg);
    if visible.is_empty() {
        let _ = writeln!(out, "{}", bf.card_top("", "", Ansi::BORDER_OK));
        let _ = writeln!(
            out,
            "{}",
            bf.card_row(&a.paint(Ansi::OK, "No errors detected."), Ansi::BORDER_OK)
        );
        let _ = writeln!(out, "{}\n", bf.card_bottom(Ansi::BORDER_OK));
        return out;
    }

    for d in &visible {
        let border = role_border(d.role);
        let code_part = d
            .code
            .as_deref()
            .map(|c| format!(" {}", a.paint(Ansi::ACCENT, &format!("[{c}]"))))
            .unwrap_or_default();
        let count_part = if d.count > 1 {
            format!(" {}", a.paint(Ansi::WARN, &format!("x{}", d.count)))
        } else {
            String::new()
        };
        let top_left = format!("{}{code_part}{count_part}", role_badge(a, d.role));
        let top_right = format!("line {}:{} · score {}", d.line_start, d.line_end, d.score);

        let _ = writeln!(
            out,
            "\n{}",
            bf.card_top(&top_left, &a.paint(Ansi::MUTED, &top_right), border)
        );

        // Wrapped headline
        for seg in wrap_plain(&d.message, bf.inner_width()) {
            let _ = writeln!(out, "{}", bf.card_row(&a.paint(Ansi::BOLD, &seg), border));
        }

        // Metadata rows
        if let Some(loc) = &d.location {
            for line in bf.card_kv("at", 7, &loc.display(), Ansi::MUTED, Ansi::ACCENT, border) {
                let _ = writeln!(out, "{line}");
            }
        }
        if let Some(step) = &d.step {
            for line in bf.card_kv("step", 7, step, Ansi::MUTED, Ansi::TEXT, border) {
                let _ = writeln!(out, "{line}");
            }
        }
        if let Some(test) = &d.test_name {
            for line in bf.card_kv("test", 7, test, Ansi::MUTED, Ansi::WARN, border) {
                let _ = writeln!(out, "{line}");
            }
        }
        if d.occurrences.len() > 1 {
            let preview: Vec<String> = d
                .occurrences
                .iter()
                .take(6)
                .map(|n| n.to_string())
                .collect();
            let suffix = if d.occurrences.len() > 6 { ", …" } else { "" };
            let txt = format!("lines {}{suffix}", preview.join(", "));
            for line in bf.card_kv("repeats", 7, &txt, Ansi::MUTED, Ansi::WARN, border) {
                let _ = writeln!(out, "{line}");
            }
        }
        if let Some(reason) = &d.causal_reason {
            for line in bf.card_kv("cause", 7, reason, Ansi::MUTED, Ansi::CASC, border) {
                let _ = writeln!(out, "{line}");
            }
        }

        // Evidence snippet divider + lines
        if !d.raw_block.is_empty() {
            let _ = writeln!(out, "{}", bf.card_divider(border));
            let limit = if d.role == Role::RootCause { 8 } else { 4 };
            let code_w = bf.inner_width().saturating_sub(2);
            for raw_line in d.raw_block.iter().take(limit) {
                for seg in wrap_preserve_indent(raw_line, code_w) {
                    let _ = writeln!(
                        out,
                        "{}",
                        bf.card_row(&format!("  {}", a.paint(Ansi::MUTED, &seg)), border)
                    );
                }
            }
            if d.raw_block.len() > limit {
                let more = format!(
                    "  … ({} more lines — inspect with `--tui`)",
                    d.raw_block.len() - limit
                );
                let _ = writeln!(out, "{}", bf.card_row(&a.paint(Ansi::DIM, &more), border));
            }
        }

        if let Some(rf) = d.stack_frames.iter().find(|f| f.is_root_frame) {
            let fn_part = rf
                .function
                .as_deref()
                .map(|f| format!("{f} "))
                .unwrap_or_default();
            for line in bf.card_kv(
                "frame",
                7,
                &format!("{fn_part}{}", rf.location()),
                Ansi::ACCENT,
                Ansi::TEXT,
                border,
            ) {
                let _ = writeln!(out, "{line}");
            }
        }

        if let Some(hint) = &d.hint {
            let _ = writeln!(out, "{}", bf.card_divider(border));
            for line in bf.card_kv(
                "hint",
                7,
                &format!("[{}] {}", hint.category, hint.summary),
                Ansi::OK,
                Ansi::TEXT,
                border,
            ) {
                let _ = writeln!(out, "{line}");
            }
            for line in bf.card_kv("fix", 7, &hint.fix, Ansi::OK, Ansi::MUTED, border) {
                let _ = writeln!(out, "{line}");
            }
        }

        let _ = writeln!(out, "{}", bf.card_bottom(border));
    }

    // Repro command card & footer
    if report.repro_command.is_some() || !report.failing_tests.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "{}",
            bf.card_top(&a.paint(Ansi::OK, "next step"), "", Ansi::BORDER_OK)
        );
        if let Some(repro) = &report.repro_command {
            for line in bf.card_kv("repro", 7, repro, Ansi::OK, Ansi::BOLD, Ansi::BORDER_OK) {
                let _ = writeln!(out, "{line}");
            }
        }
        if !report.failing_tests.is_empty() {
            let names: Vec<&str> = report
                .failing_tests
                .iter()
                .take(5)
                .map(|t| t.name.as_str())
                .collect();
            let more = if report.failing_tests.len() > 5 {
                format!(" (+{} more)", report.failing_tests.len() - 5)
            } else {
                String::new()
            };
            for line in bf.card_kv(
                "tests",
                7,
                &format!("{}{more}", names.join(", ")),
                Ansi::MUTED,
                Ansi::TEXT,
                Ansi::BORDER_OK,
            ) {
                let _ = writeln!(out, "{line}");
            }
        }
        let _ = writeln!(out, "{}", bf.card_bottom(Ansi::BORDER_OK));
    }

    let hidden = report.items(cfg.dedup).len().saturating_sub(visible.len());
    if hidden > 0 {
        let _ = writeln!(
            out,
            "{}",
            a.paint(
                Ansi::MUTED,
                &format!(
                    "  +{hidden} additional diagnostics hidden  ·  use --all, --warnings, --max 0, or --tui"
                )
            )
        );
    }
    out.push('\n');
    out
}

pub fn render_compact(report: &AnalysisReport, cfg: &RenderConfig) -> String {
    let a = Ansi { enabled: cfg.color };
    let mut out = String::new();
    let visible = select_visible(report, cfg);
    if visible.is_empty() {
        let _ = writeln!(
            out,
            "OK ({} lines scanned, 0 errors)",
            report.stats.total_lines
        );
        return out;
    }

    for d in visible {
        let badge = role_badge(&a, d.role);
        let loc = d
            .location
            .as_ref()
            .map(SourceLocationDisplay::fmt)
            .unwrap_or_else(|| format!("L{}", d.line_start));
        let code = d.code.as_deref().unwrap_or(d.kind.as_str());
        let cnt = if d.count > 1 {
            format!(" (x{})", d.count)
        } else {
            String::new()
        };
        let _ = writeln!(out, "{badge} {loc} [{code}] {}{cnt}", d.message);
    }
    if let Some(repro) = &report.repro_command {
        let _ = writeln!(out, "repro: {repro}");
    }
    out
}

trait SourceLocationDisplay {
    fn fmt(&self) -> String;
}

impl SourceLocationDisplay for crate::core::model::SourceLocation {
    fn fmt(&self) -> String {
        self.display()
    }
}

pub fn render_markdown(report: &AnalysisReport, cfg: &RenderConfig) -> String {
    let mut out = String::new();
    let fmt_label = match &report.envelope_format {
        Some(env) => format!("{env} -> {}", report.detected_format_name),
        None => report.detected_format_name.clone(),
    };

    let _ = writeln!(out, "## logcut Failure Summary");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "| Format | Lines Cut | Root | Errors | Cascades | Warnings | Exit |"
    );
    let _ = writeln!(out, "|---|---:|---:|---:|---:|---:|---:|");
    let exit_str = report
        .exit_code
        .map(|c| c.to_string())
        .unwrap_or_else(|| "-".into());
    let _ = writeln!(
        out,
        "| `{fmt_label}` | {} -> {} ({:.1}%) | {} | {} | {} | {} | `{exit_str}` |",
        report.stats.total_lines,
        report.stats.emitted_lines,
        report.stats.reduction_pct,
        report.stats.root_causes,
        report.stats.secondary_errors,
        report.stats.cascades,
        report.stats.warnings,
    );
    let _ = writeln!(out);

    let visible = select_visible(report, cfg);
    if visible.is_empty() {
        let _ = writeln!(out, "No errors detected.");
        return out;
    }

    for d in visible {
        let badge = match d.role {
            Role::RootCause => "ROOT CAUSE",
            Role::Secondary => "ERROR",
            Role::Cascade => "CASCADE",
            Role::Warning => "WARNING",
        };
        let code = d
            .code
            .as_deref()
            .map(|c| format!(" `{c}`"))
            .unwrap_or_default();
        let cnt = if d.count > 1 {
            format!(" (x{})", d.count)
        } else {
            String::new()
        };
        let _ = writeln!(out, "### [{badge}]{code} {}{cnt}", d.message);

        let mut meta = vec![format!("Lines `{}:{}`", d.line_start, d.line_end)];
        if let Some(loc) = &d.location {
            meta.push(format!("Location `{}`", loc.display()));
        }
        if let Some(step) = &d.step {
            meta.push(format!("Step `{step}`"));
        }
        let _ = writeln!(out, "- {}", meta.join(" · "));

        if let Some(reason) = &d.causal_reason {
            let _ = writeln!(out, "- **Why:** {reason}");
        }
        if let Some(hint) = &d.hint {
            let _ = writeln!(
                out,
                "- **Hint (`{}`):** {} — {}",
                hint.category, hint.summary, hint.fix
            );
        }

        let _ = writeln!(out, "```text");
        for line in d.raw_block.iter().take(10) {
            let _ = writeln!(out, "{line}");
        }
        let _ = writeln!(out, "```");
        let _ = writeln!(out);
    }

    if let Some(repro) = &report.repro_command {
        let _ = writeln!(out, "**Reproduce locally:**");
        let _ = writeln!(out, "```sh\n{repro}\n```");
    }

    out
}

pub fn render_json(report: &AnalysisReport) -> Result<String> {
    serde_json::to_string_pretty(report).context("serializing AnalysisReport to JSON")
}

pub fn has_errors(report: &AnalysisReport) -> bool {
    report
        .diagnostics
        .iter()
        .any(|d| d.severity >= Severity::Error)
}
