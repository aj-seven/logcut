use anyhow::Result;
use clap::Parser;
use logcut::cli::{AnalyzeOptions, Cli, Commands, OutputMode, RulesAction};
use logcut::core::analyze::{AnalyzeConfig, analyze};
use logcut::core::catalog::{Catalog, catalog_file_counts, render_toml_by_filter};
use logcut::core::normalize::normalize_input;
use logcut::core::rules::{BUILTIN_RULES_TOML, CompiledRuleSet};
use logcut::io::boxfmt::{Ansi, BoxFmt, Column, terminal_width, wrap_plain};
use logcut::io::input::{LoadedInput, exec_command, fetch_gh_failed_logs, read_path_or_stdin};
use logcut::io::render::{
    RenderConfig, has_errors, render_compact, render_json, render_markdown, render_plain,
};
use logcut::ui::{run_tui, tty_available};
use std::io::{self, ErrorKind, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("logcut: error: {err:#}");
            ExitCode::from(2)
        }
    }
}

// Ignore BrokenPipe so commands like `logcut rules dump-catalog rust | head` exit cleanly.
fn write_stdout(s: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    if let Err(e) = out.write_all(s.as_bytes()) {
        if e.kind() == ErrorKind::BrokenPipe {
            return Ok(());
        }
        return Err(e.into());
    }
    Ok(())
}

fn cli_color_enabled() -> bool {
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    io::stdout().is_terminal() && !no_color
}

fn col(header: &str, width: usize, right: bool) -> Column<'_> {
    Column {
        header,
        width,
        right,
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Rules { action }) => handle_rules(action),
        Some(Commands::Exec { opts, cmd }) => {
            let loaded = exec_command(&cmd)?;
            let (child_code, fallback_code) = run_analysis(loaded, &opts)?;
            Ok(match child_code {
                Some(c) => ExitCode::from((c & 0xff) as u8),
                None => fallback_code,
            })
        }
        Some(Commands::Gh { run_id, repo, opts }) => {
            let loaded = fetch_gh_failed_logs(run_id.as_deref(), repo.as_deref())?;
            Ok(run_analysis(loaded, &opts)?.1)
        }
        None => {
            let loaded = read_path_or_stdin(cli.input.as_deref())?;
            Ok(run_analysis(loaded, &cli.opts)?.1)
        }
    }
}

fn handle_rules(action: RulesAction) -> Result<ExitCode> {
    let bf = BoxFmt::new(cli_color_enabled(), terminal_width());
    match action {
        RulesAction::Dump => {
            write_stdout(BUILTIN_RULES_TOML)?;
            Ok(ExitCode::SUCCESS)
        }
        RulesAction::DumpCatalog { name } => {
            write_stdout(&render_toml_by_filter(name.as_deref())?)?;
            Ok(ExitCode::SUCCESS)
        }
        RulesAction::Stats { catalog } => print_rules_stats(&bf, catalog.as_deref()),
        RulesAction::Lookup { code, catalog } => print_rules_lookup(&bf, &code, catalog.as_deref()),
        RulesAction::Search {
            query,
            limit,
            catalog,
        } => print_rules_search(&bf, &query, limit, catalog.as_deref()),
        RulesAction::List { rules } => print_rules_list(&bf, rules.as_deref()),
        RulesAction::Validate { path } => print_rules_validate(&bf, path.as_deref()),
    }
}

fn print_rules_stats(bf: &BoxFmt, catalog_path: Option<&Path>) -> Result<ExitCode> {
    let a = &bf.ansi;
    let rs = CompiledRuleSet::load_builtin()?.summary();
    let cat = Catalog::load_with_override(catalog_path)?;
    let mut files: Vec<(&str, usize)> = catalog_file_counts().to_vec();
    files.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(y.0)));
    let max_f = files.first().map(|(_, c)| *c).unwrap_or(1).max(1);

    let file_rows: Vec<_> = files
        .iter()
        .map(|(fname, cnt)| {
            let filled = (*cnt * 20).div_ceil(max_f).clamp(1, 20);
            let bar = format!("{}{}", "█".repeat(filled), "░".repeat(20 - filled));
            vec![
                ((*fname).to_string(), Ansi::ACCENT),
                (cnt.to_string(), Ansi::BOLD),
                (bar, Ansi::OK),
            ]
        })
        .collect();

    let sec_rows: Vec<_> = cat
        .section_counts()
        .into_iter()
        .map(|(sec, cnt)| vec![(sec, Ansi::TEXT), (cnt.to_string(), Ansi::BOLD)])
        .collect();

    let out = format!(
        "\n{}\n{}\n{}\n{}\n\n{}\n{}\n",
        bf.card_top(
            &a.paint(Ansi::BOLD, "logcut rules"),
            &a.paint(Ansi::OK, "offline"),
            Ansi::BORDER_ACCENT,
        ),
        bf.card_row(
            &format!(
                "{}  {} formats · {} grammar rules · {} hints",
                a.paint(Ansi::MUTED, "rules.toml    "),
                rs.format_count,
                rs.total_rules,
                rs.total_hints
            ),
            Ansi::BORDER_ACCENT,
        ),
        bf.card_row(
            &format!(
                "{}  {} files · {} entries",
                a.paint(Ansi::MUTED, "catalog/*.toml"),
                files.len(),
                cat.total_entries()
            ),
            Ansi::BORDER_ACCENT,
        ),
        bf.card_bottom(Ansi::BORDER_ACCENT),
        bf.table(
            "Catalog Files",
            &format!("{} files", files.len()),
            &[
                col("FILE", 24, false),
                col("ENTRIES", 8, true),
                col("SHARE", 22, false),
            ],
            &file_rows,
            Some("Drop a new rules/catalog/<lang>.toml and rebuild to extend"),
        ),
        bf.table(
            "Lookup Sections",
            &format!("{} total entries", cat.total_entries()),
            &[col("SECTION", 18, false), col("ENTRIES", 9, true)],
            &sec_rows,
            None,
        ),
    );
    write_stdout(&out)?;
    Ok(ExitCode::SUCCESS)
}

fn print_rules_lookup(bf: &BoxFmt, code: &str, catalog_path: Option<&Path>) -> Result<ExitCode> {
    let a = &bf.ansi;
    let cat = Catalog::load_with_override(catalog_path)?;
    let hits = cat.lookup_any(code);
    if hits.is_empty() {
        eprintln!("No catalog entry found for `{code}`.");
        return Ok(ExitCode::from(1));
    }

    let mut out = String::new();
    for h in hits {
        let right = format!("{} · {}", h.section, h.category);
        out.push('\n');
        out.push_str(&bf.card_top(
            &a.paint(Ansi::ACCENT, &h.code),
            &a.paint(Ansi::MUTED, &right),
            Ansi::BORDER_ACCENT,
        ));
        out.push('\n');
        for seg in wrap_plain(&h.summary, bf.inner_width()) {
            out.push_str(&bf.card_row(&a.paint(Ansi::TEXT, &seg), Ansi::BORDER_ACCENT));
            out.push('\n');
        }
        if let Some(fix) = h.fix {
            out.push_str(&bf.card_divider(Ansi::BORDER_ACCENT));
            out.push('\n');
            for line in bf.card_kv("fix", 4, &fix, Ansi::OK, Ansi::MUTED, Ansi::BORDER_ACCENT) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out.push_str(&bf.card_bottom(Ansi::BORDER_ACCENT));
        out.push('\n');
    }
    out.push('\n');
    write_stdout(&out)?;
    Ok(ExitCode::SUCCESS)
}

fn print_rules_search(
    bf: &BoxFmt,
    query: &str,
    limit: usize,
    catalog_path: Option<&Path>,
) -> Result<ExitCode> {
    let a = &bf.ansi;
    let cat = Catalog::load_with_override(catalog_path)?;
    let hits = cat.search(query, limit);
    if hits.is_empty() {
        let out = format!(
            "\n{}\n{}\n{}\n\n",
            bf.card_top(&a.paint(Ansi::WARN, "rules search"), "", Ansi::BORDER_DIM),
            bf.card_row(
                &a.paint(Ansi::MUTED, &format!("No matches for `{query}`.")),
                Ansi::BORDER_DIM,
            ),
            bf.card_bottom(Ansi::BORDER_DIM),
        );
        write_stdout(&out)?;
        return Ok(ExitCode::SUCCESS);
    }

    let scope_w = hits
        .iter()
        .map(|h| h.section.len())
        .max()
        .unwrap_or(6)
        .clamp(6, 12);
    let code_w = hits
        .iter()
        .map(|h| h.code.len())
        .max()
        .unwrap_or(8)
        .clamp(8, 30);
    let cat_w = hits
        .iter()
        .map(|h| h.category.len())
        .max()
        .unwrap_or(8)
        .clamp(8, 16);
    // Reserve borders/separators: `│ ` + 3 * ` │ ` + ` │` = 13 chars.
    let desc_w = bf
        .width
        .saturating_sub(13 + scope_w + code_w + cat_w)
        .max(24);
    let rows: Vec<_> = hits
        .iter()
        .map(|h| {
            vec![
                (h.section.clone(), Ansi::MUTED),
                (h.code.clone(), Ansi::ACCENT),
                (h.category.clone(), Ansi::WARN),
                (h.summary.clone(), Ansi::TEXT),
            ]
        })
        .collect();
    let foot = if limit > 0 && hits.len() == limit {
        format!("showing first {limit} matches  ·  pass `-n 0` for all")
    } else {
        format!("{} match(es)", hits.len())
    };
    let out = format!(
        "\n{}\n",
        bf.table(
            &format!("search: \"{query}\""),
            &format!("{} catalog entries", cat.total_entries()),
            &[
                col("SCOPE", scope_w, false),
                col("CODE", code_w, false),
                col("CATEGORY", cat_w, false),
                col("DESCRIPTION", desc_w, false),
            ],
            &rows,
            Some(&foot),
        )
    );
    write_stdout(&out)?;
    Ok(ExitCode::SUCCESS)
}

fn print_rules_list(bf: &BoxFmt, rules_path: Option<&Path>) -> Result<ExitCode> {
    let set = CompiledRuleSet::load_with_override(rules_path, false)?;
    let summary = set.summary();
    let rows: Vec<_> = set
        .formats
        .iter()
        .map(|f| {
            let kind = if f.envelope { "envelope" } else { "toolchain" };
            vec![
                (f.id.clone(), Ansi::ACCENT),
                (kind.to_string(), Ansi::MUTED),
                (f.priority.to_string(), Ansi::TEXT),
                (f.rules.len().to_string(), Ansi::BOLD),
                (f.hints.len().to_string(), Ansi::OK),
                (f.display_name.clone(), Ansi::TEXT),
            ]
        })
        .collect();
    let name_w = bf.width.saturating_sub(19 + 16 + 9 + 4 + 5 + 5).max(20);
    let out = format!(
        "\n{}\n",
        bf.table(
            "logcut grammar packs",
            &format!(
                "schema v{} · {} rules · {} hints",
                summary.schema_version, summary.total_rules, summary.total_hints
            ),
            &[
                col("ID", 16, false),
                col("KIND", 9, false),
                col("PRIO", 4, true),
                col("RULES", 5, true),
                col("HINTS", 5, true),
                col("DISPLAY NAME", name_w, false),
            ],
            &rows,
            None,
        )
    );
    write_stdout(&out)?;
    Ok(ExitCode::SUCCESS)
}

fn print_rules_validate(bf: &BoxFmt, path: Option<&Path>) -> Result<ExitCode> {
    let a = &bf.ansi;
    let summary = match path {
        Some(p) => CompiledRuleSet::validate_file(p)?,
        None => CompiledRuleSet::load_builtin()?.summary(),
    };
    let out = format!(
        "\n{}\n{}\n{}\n\n",
        bf.card_top(
            &a.paint(Ansi::OK, "OK · rules valid"),
            &a.paint(Ansi::MUTED, &format!("schema v{}", summary.schema_version)),
            Ansi::BORDER_OK,
        ),
        bf.card_row(
            &format!(
                "{} formats  ·  {} rules  ·  {} hints compiled",
                summary.format_count, summary.total_rules, summary.total_hints
            ),
            Ansi::BORDER_OK,
        ),
        bf.card_bottom(Ansi::BORDER_OK),
    );
    write_stdout(&out)?;
    Ok(ExitCode::SUCCESS)
}

fn run_analysis(loaded: LoadedInput, opts: &AnalyzeOptions) -> Result<(Option<i32>, ExitCode)> {
    let rules = CompiledRuleSet::load_with_override(opts.rules.as_deref(), opts.replace_rules)?;
    let catalog = Catalog::load_with_override(opts.catalog.as_deref())?;
    let mut normalized = normalize_input(&loaded.content);
    let report = analyze(
        &mut normalized,
        &rules,
        &catalog,
        &AnalyzeConfig {
            source_label: loaded.source_label,
            forced_format: opts.format.clone(),
            command: loaded.command,
            exit_code: loaded.exit_code,
            duration_ms: loaded.duration_ms,
            context_lines: opts.context,
        },
    )?;

    let stdout_is_tty = io::stdout().is_terminal();
    let mode = opts.resolved_output(stdout_is_tty, tty_available());
    let env_no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let render_cfg = RenderConfig {
        color: stdout_is_tty && !opts.no_color && !env_no_color,
        dedup: opts.dedup(),
        show_warnings: opts.show_warnings(),
        show_cascades: opts.show_cascades(),
        max_items: opts.max,
    };

    match mode {
        OutputMode::Tui => run_tui(
            &report,
            &normalized,
            opts.dedup(),
            opts.show_warnings(),
            opts.show_cascades(),
        )?,
        OutputMode::Plain | OutputMode::Auto => write_stdout(&render_plain(&report, &render_cfg))?,
        OutputMode::Compact => write_stdout(&render_compact(&report, &render_cfg))?,
        OutputMode::Md => write_stdout(&render_markdown(&report, &render_cfg))?,
        OutputMode::Json => {
            let mut j = render_json(&report)?;
            j.push('\n');
            write_stdout(&j)?;
        }
    }

    let exit = if opts.fail_on_error && has_errors(&report) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    };
    Ok((loaded.exit_code, exit))
}
