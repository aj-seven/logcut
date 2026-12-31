use crate::core::model::{AnalysisReport, Diagnostic, NormalizedLog, Role};
use crate::io::render::{RenderConfig, render_markdown};
use crate::ui::theme::{Theme, role_style};
use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Paragraph, Row, Table, Tabs, Wrap,
};
use ratatui::{Frame, Terminal};
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::panic;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Diagnostics,
    RawLog,
    Breakdown,
    Pipeline,
}

impl ActiveTab {
    const ALL: [Self; 4] = [
        Self::Diagnostics,
        Self::RawLog,
        Self::Breakdown,
        Self::Pipeline,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Diagnostics => " 1 Diagnostics ",
            Self::RawLog => " 2 Raw Log ",
            Self::Breakdown => " 3 Breakdown ",
            Self::Pipeline => " 4 Pipeline ",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Diagnostics => 0,
            Self::RawLog => 1,
            Self::Breakdown => 2,
            Self::Pipeline => 3,
        }
    }

    fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Rank,
    Line,
    Count,
}

impl SortMode {
    fn label(self) -> &'static str {
        match self {
            Self::Rank => "rank",
            Self::Line => "line",
            Self::Count => "count",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Rank => Self::Line,
            Self::Line => Self::Count,
            Self::Count => Self::Rank,
        }
    }
}

pub struct App<'a> {
    pub report: &'a AnalysisReport,
    pub log: &'a NormalizedLog,
    pub tab: ActiveTab,
    pub show_help: bool,
    pub show_cascades: bool,
    pub show_warnings: bool,
    pub dedup: bool,
    pub hide_noise_in_raw: bool,
    sort_mode: SortMode,
    search_mode: bool,
    search_query: String,
    list_state: ListState,
    raw_scroll: usize,
    raw_selected_line: usize,
    detail_scroll: u16,
    status_msg: Option<String>,
    theme: Theme,
}

impl<'a> App<'a> {
    pub fn new(
        report: &'a AnalysisReport,
        log: &'a NormalizedLog,
        dedup: bool,
        show_warnings: bool,
        show_cascades: bool,
    ) -> Self {
        let list_state = ListState::default();
        let mut app = Self {
            report,
            log,
            tab: ActiveTab::Diagnostics,
            show_help: false,
            show_cascades,
            show_warnings,
            dedup,
            hide_noise_in_raw: false,
            sort_mode: SortMode::Rank,
            search_mode: false,
            search_query: String::new(),
            list_state,
            raw_scroll: 0,
            raw_selected_line: 1,
            detail_scroll: 0,
            status_msg: None,
            theme: Theme::default(),
        };
        if !app.filtered_indices().is_empty() {
            app.list_state.select(Some(0));
            if let Some(d) = app.selected_diagnostic() {
                app.raw_selected_line = d.line_start;
            }
        }
        app
    }

    fn filtered_indices(&self) -> Vec<usize> {
        let items = self.report.items(self.dedup);
        let q = self.search_query.trim().to_ascii_lowercase();
        let mut out: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, d)| match d.role {
                Role::RootCause | Role::Secondary => true,
                Role::Cascade => self.show_cascades,
                Role::Warning => self.show_warnings,
            })
            .filter(|(_, d)| {
                if q.is_empty() {
                    return true;
                }
                d.message.to_ascii_lowercase().contains(&q)
                    || d.code
                        .as_deref()
                        .is_some_and(|c| c.to_ascii_lowercase().contains(&q))
                    || d.location
                        .as_ref()
                        .is_some_and(|l| l.file.to_ascii_lowercase().contains(&q))
                    || d.step
                        .as_deref()
                        .is_some_and(|s| s.to_ascii_lowercase().contains(&q))
                    || d.kind.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();

        out.sort_by(|&ai, &bi| {
            let a = &items[ai];
            let b = &items[bi];
            match self.sort_mode {
                SortMode::Rank => {
                    let ra = (a.role != Role::RootCause) as u8;
                    let rb = (b.role != Role::RootCause) as u8;
                    ra.cmp(&rb)
                        .then_with(|| b.score.cmp(&a.score))
                        .then_with(|| a.line_start.cmp(&b.line_start))
                }
                SortMode::Line => a.line_start.cmp(&b.line_start),
                SortMode::Count => b.count.cmp(&a.count).then_with(|| b.score.cmp(&a.score)),
            }
        });
        out
    }

    fn selected_diagnostic(&self) -> Option<&Diagnostic> {
        let indices = self.filtered_indices();
        let pos = self.list_state.selected()?;
        let item_idx = *indices.get(pos)?;
        self.report.items(self.dedup).get(item_idx)
    }

    fn clamp_selection(&mut self) {
        let len = self.filtered_indices().len();
        if len == 0 {
            self.list_state.select(None);
        } else {
            let cur = self.list_state.selected().unwrap_or(0).min(len - 1);
            self.list_state.select(Some(cur));
        }
        self.detail_scroll = 0;
    }

    fn move_selection(&mut self, delta: isize) {
        match self.tab {
            ActiveTab::Diagnostics => {
                let len = self.filtered_indices().len();
                if len == 0 {
                    return;
                }
                let cur = self.list_state.selected().unwrap_or(0) as isize;
                let next = (cur + delta).clamp(0, (len - 1) as isize) as usize;
                self.list_state.select(Some(next));
                self.detail_scroll = 0;
                if let Some(d) = self.selected_diagnostic() {
                    self.raw_selected_line = d.line_start;
                }
            }
            ActiveTab::RawLog => {
                let max = self.raw_visible_lines().len().saturating_sub(1) as isize;
                let next = (self.raw_scroll as isize + delta).clamp(0, max) as usize;
                self.raw_scroll = next;
            }
            ActiveTab::Breakdown | ActiveTab::Pipeline => {}
        }
    }

    fn raw_visible_lines(&self) -> Vec<&crate::core::model::LogLine> {
        self.log
            .lines
            .iter()
            .filter(|l| !self.hide_noise_in_raw || !l.is_noise)
            .collect()
    }

    fn jump_to_selected_in_raw(&mut self) {
        let Some(d) = self.selected_diagnostic() else {
            return;
        };
        let target = d.line_start;
        self.raw_selected_line = target;
        let vis = self.raw_visible_lines();
        if let Some(pos) = vis.iter().position(|l| l.line_no >= target) {
            self.raw_scroll = pos.saturating_sub(4);
        }
        self.tab = ActiveTab::RawLog;
    }

    fn copy_selected_osc52(&mut self) {
        let Some(d) = self.selected_diagnostic() else {
            self.status_msg = Some("Nothing selected to copy".into());
            return;
        };
        let mut text = format!(
            "[{}]{} {}\nline {}:{}\n",
            d.role.badge().trim(),
            d.code
                .as_deref()
                .map(|c| format!(" [{c}]"))
                .unwrap_or_default(),
            d.message,
            d.line_start,
            d.line_end
        );
        if let Some(loc) = &d.location {
            text.push_str(&format!("at {}\n", loc.display()));
        }
        if let Some(r) = d
            .repro_command
            .as_ref()
            .or(self.report.repro_command.as_ref())
        {
            text.push_str(&format!("repro: {r}\n"));
        }
        let encoded = encode_base64(text.as_bytes());
        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b]52;c;{encoded}\x07");
        let _ = stdout.flush();
        self.status_msg = Some("Copied diagnostic via OSC 52".into());
    }

    fn export_markdown(&mut self) {
        let md = render_markdown(
            self.report,
            &RenderConfig {
                color: false,
                dedup: self.dedup,
                show_warnings: self.show_warnings,
                show_cascades: self.show_cascades,
                max_items: 0,
            },
        );
        let path = "logcut-report.md";
        match fs::write(path, md) {
            Ok(_) => self.status_msg = Some(format!("Exported Markdown to {path}")),
            Err(e) => self.status_msg = Some(format!("Export failed: {e}")),
        }
    }
}

/// Returns true if a controlling TTY is reachable (even when stdin is piped).
pub fn tty_available() -> bool {
    if io::stdout().is_terminal() {
        return true;
    }
    #[cfg(unix)]
    {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .is_ok()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

pub fn run_tui(
    report: &AnalysisReport,
    log: &NormalizedLog,
    dedup: bool,
    show_warnings: bool,
    show_cascades: bool,
) -> Result<()> {
    let orig_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        orig_hook(info);
    }));

    enable_raw_mode().context("enabling terminal raw mode")?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).context("entering alternate screen")?;
    let _guard = TerminalGuard;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).context("initializing Ratatui terminal")?;
    let mut app = App::new(report, log, dedup, show_warnings, show_cascades);

    loop {
        terminal.draw(|f| render_app_frame(f, &mut app))?;

        if !event::poll(Duration::from_millis(120))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }

        // Ctrl-C always exits cleanly
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            break;
        }

        if app.search_mode {
            match key.code {
                KeyCode::Esc => {
                    app.search_query.clear();
                    app.search_mode = false;
                    app.clamp_selection();
                }
                KeyCode::Enter => {
                    app.search_mode = false;
                }
                KeyCode::Backspace => {
                    app.search_query.pop();
                    app.clamp_selection();
                }
                KeyCode::Char(ch) => {
                    app.search_query.push(ch);
                    app.clamp_selection();
                }
                _ => {}
            }
            continue;
        }

        if app.show_help {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')
            ) {
                app.show_help = false;
            }
            continue;
        }

        app.status_msg = None;

        match key.code {
            KeyCode::Char('q') => break,
            KeyCode::Esc => {
                if !app.search_query.is_empty() {
                    app.search_query.clear();
                    app.clamp_selection();
                } else {
                    break;
                }
            }
            KeyCode::Char('?') => app.show_help = true,
            KeyCode::Char('1') => app.tab = ActiveTab::Diagnostics,
            KeyCode::Char('2') => app.tab = ActiveTab::RawLog,
            KeyCode::Char('3') => app.tab = ActiveTab::Breakdown,
            KeyCode::Char('4') => app.tab = ActiveTab::Pipeline,
            KeyCode::Tab => app.tab = app.tab.next(),
            KeyCode::BackTab => app.tab = app.tab.prev(),
            KeyCode::Char('j') | KeyCode::Down => app.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => app.move_selection(-1),
            KeyCode::PageDown | KeyCode::Char('d')
                if key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                app.move_selection(12);
            }
            KeyCode::PageDown => app.move_selection(12),
            KeyCode::PageUp => app.move_selection(-12),
            KeyCode::Char('g') | KeyCode::Home => app.move_selection(-100_000),
            KeyCode::Char('G') | KeyCode::End => app.move_selection(100_000),
            KeyCode::Char('J') => {
                app.detail_scroll = app.detail_scroll.saturating_add(3);
            }
            KeyCode::Char('K') => {
                app.detail_scroll = app.detail_scroll.saturating_sub(3);
            }
            KeyCode::Char('/') => {
                app.search_mode = true;
                app.tab = ActiveTab::Diagnostics;
            }
            KeyCode::Char('c') => {
                app.show_cascades = !app.show_cascades;
                app.clamp_selection();
                app.status_msg = Some(format!(
                    "Cascades {}",
                    if app.show_cascades { "shown" } else { "hidden" }
                ));
            }
            KeyCode::Char('w') => {
                app.show_warnings = !app.show_warnings;
                app.clamp_selection();
                app.status_msg = Some(format!(
                    "Warnings {}",
                    if app.show_warnings { "shown" } else { "hidden" }
                ));
            }
            KeyCode::Char('d') => {
                app.dedup = !app.dedup;
                app.clamp_selection();
                app.status_msg = Some(format!(
                    "Deduplication {}",
                    if app.dedup { "on" } else { "off" }
                ));
            }
            KeyCode::Char('n') => {
                app.hide_noise_in_raw = !app.hide_noise_in_raw;
                app.raw_scroll = 0;
                app.status_msg = Some(format!(
                    "Raw noise lines {}",
                    if app.hide_noise_in_raw {
                        "hidden"
                    } else {
                        "shown"
                    }
                ));
            }
            KeyCode::Char('s') => {
                app.sort_mode = app.sort_mode.next();
                app.clamp_selection();
                app.status_msg = Some(format!("Sort: {}", app.sort_mode.label()));
            }
            KeyCode::Enter => {
                if app.tab == ActiveTab::Diagnostics {
                    app.jump_to_selected_in_raw();
                }
            }
            KeyCode::Char('y') => app.copy_selected_osc52(),
            KeyCode::Char('e') => app.export_markdown(),
            _ => {}
        }
    }

    Ok(())
}

/// Renders one frame (public for headless `TestBackend` verification tests).
pub fn render_app_frame(frame: &mut Frame<'_>, app: &mut App<'_>) {
    let t = app.theme;
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(t.bg)), area);

    let root_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Top header & KPI summary
            Constraint::Length(2), // Tab bar
            Constraint::Min(8),    // Main content
            Constraint::Length(1), // Footer status / keybinds
        ])
        .split(area);

    render_header(frame, root_chunks[0], app);
    render_tabs(frame, root_chunks[1], app);

    match app.tab {
        ActiveTab::Diagnostics => render_diagnostics_tab(frame, root_chunks[2], app),
        ActiveTab::RawLog => render_raw_tab(frame, root_chunks[2], app),
        ActiveTab::Breakdown => render_breakdown_tab(frame, root_chunks[2], app),
        ActiveTab::Pipeline => render_pipeline_tab(frame, root_chunks[2], app),
    }

    render_footer(frame, root_chunks[3], app);

    if app.show_help {
        render_help_modal(frame, area, t);
    }
}

fn render_header(frame: &mut Frame<'_>, area: Rect, app: &App<'_>) {
    let t = app.theme;
    let r = app.report;
    let fmt_str = match &r.envelope_format {
        Some(env) => format!("{env} -> {}", r.detected_format_name),
        None => r.detected_format_name.clone(),
    };
    let exit_span = match r.exit_code {
        Some(0) => Span::styled(
            " exit 0 ",
            Style::default().fg(t.hint).add_modifier(Modifier::BOLD),
        ),
        Some(c) => Span::styled(
            format!(" exit {c} "),
            Style::default().fg(t.root).add_modifier(Modifier::BOLD),
        ),
        None => Span::raw(""),
    };

    let line = Line::from(vec![
        Span::styled(
            " logcut ",
            Style::default()
                .fg(t.bg)
                .bg(t.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            fmt_str,
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  │  ", Style::default().fg(t.border)),
        Span::styled(
            format!(
                "{} -> {} lines ({:.1}% cut)",
                r.stats.total_lines, r.stats.emitted_lines, r.stats.reduction_pct
            ),
            Style::default().fg(t.text),
        ),
        Span::styled("  │  ", Style::default().fg(t.border)),
        Span::styled(
            format!("ROOT {}", r.stats.root_causes),
            Style::default().fg(t.root).add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            format!("ERR {}", r.stats.secondary_errors),
            Style::default().fg(t.err),
        ),
        Span::raw("  "),
        Span::styled(
            format!("CASC {}", r.stats.cascades),
            Style::default().fg(t.cascade),
        ),
        Span::raw("  "),
        Span::styled(
            format!("WARN {}", r.stats.warnings),
            Style::default().fg(t.warn),
        ),
        Span::raw("  "),
        exit_span,
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.border))
        .style(Style::default().bg(t.surface))
        .title(Span::styled(
            format!(" {} ", r.source_label),
            Style::default().fg(t.muted),
        ));
    frame.render_widget(Paragraph::new(line).block(block), area);
}

fn render_tabs(frame: &mut Frame<'_>, area: Rect, app: &App<'_>) {
    let t = app.theme;
    let titles: Vec<Line<'_>> = ActiveTab::ALL
        .iter()
        .map(|tab| Line::from(tab.title()))
        .collect();
    let tabs = Tabs::new(titles)
        .select(app.tab.index())
        .style(Style::default().fg(t.muted).bg(t.bg))
        .highlight_style(
            Style::default()
                .fg(t.text)
                .bg(t.selected_bg)
                .add_modifier(Modifier::BOLD),
        )
        .divider(Span::styled("│", Style::default().fg(t.border)));

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(40), Constraint::Length(34)])
        .split(area);
    frame.render_widget(tabs, cols[0]);

    let badges = Line::from(vec![
        toggle_pill("dedup", app.dedup, t),
        Span::raw(" "),
        toggle_pill("casc", app.show_cascades, t),
        Span::raw(" "),
        toggle_pill("warn", app.show_warnings, t),
        Span::raw(" "),
        Span::styled(
            format!("sort:{}", app.sort_mode.label()),
            Style::default().fg(t.muted),
        ),
    ]);
    frame.render_widget(Paragraph::new(badges), cols[1]);
}

fn toggle_pill(label: &str, on: bool, t: Theme) -> Span<'static> {
    if on {
        Span::styled(format!("[{label}]"), Style::default().fg(t.hint))
    } else {
        Span::styled(format!(" {label} "), Style::default().fg(t.border))
    }
}

fn render_diagnostics_tab(frame: &mut Frame<'_>, area: Rect, app: &mut App<'_>) {
    let t = app.theme;
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(44), Constraint::Percentage(56)])
        .split(area);

    // Left: filterable list
    let indices = app.filtered_indices();
    let items_src = app.report.items(app.dedup);
    let list_items: Vec<ListItem<'_>> = indices
        .iter()
        .map(|&idx| {
            let d = &items_src[idx];
            let (badge, badge_color) = role_style(d.role, t);
            let code_txt = d
                .code
                .as_deref()
                .map(|c| format!(" {c}"))
                .unwrap_or_default();
            let loc_txt = d
                .location
                .as_ref()
                .map(|l| l.display())
                .unwrap_or_else(|| format!("L{}", d.line_start));
            let cnt_txt = if d.count > 1 {
                format!(" x{}", d.count)
            } else {
                String::new()
            };
            let title_max = cols[0].width.saturating_sub(14) as usize;
            let msg = truncate_str(&d.message, title_max.max(16));
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(
                        format!(" {badge} "),
                        Style::default()
                            .fg(t.bg)
                            .bg(badge_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(code_txt, Style::default().fg(t.accent)),
                    Span::styled(cnt_txt, Style::default().fg(t.warn)),
                    Span::raw(" "),
                    Span::styled(loc_txt, Style::default().fg(t.muted)),
                ]),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(msg, Style::default().fg(t.text)),
                ]),
            ])
        })
        .collect();

    let list_title = if app.search_mode {
        format!(" Diagnostics ({}) — /{}▌ ", indices.len(), app.search_query)
    } else if !app.search_query.is_empty() {
        format!(
            " Diagnostics ({}) — filter: '{}' ",
            indices.len(),
            app.search_query
        )
    } else {
        format!(" Diagnostics ({}) ", indices.len())
    };

    let list = List::new(list_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(if app.search_mode {
                    t.warn
                } else {
                    t.border_active
                }))
                .style(Style::default().bg(t.surface))
                .title(Span::styled(list_title, Style::default().fg(t.text))),
        )
        .highlight_style(
            Style::default()
                .bg(t.selected_bg)
                .add_modifier(Modifier::BOLD),
        );

    frame.render_stateful_widget(list, cols[0], &mut app.list_state);

    // Right: diagnostic details
    let selected = app.selected_diagnostic().cloned();
    let detail_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.border))
        .style(Style::default().bg(t.surface))
        .title(Span::styled(" Details ", Style::default().fg(t.accent)));

    let lines = match selected {
        Some(d) => build_detail_lines(&d, app.report, t),
        None => vec![Line::from(Span::styled(
            "No diagnostics match the current filter. Press `c` (cascades), `w` (warnings), or `Esc` to clear search.",
            Style::default().fg(t.muted),
        ))],
    };

    frame.render_widget(
        Paragraph::new(lines)
            .block(detail_block)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll, 0)),
        cols[1],
    );
}

fn build_detail_lines(d: &Diagnostic, report: &AnalysisReport, t: Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let (badge, badge_color) = role_style(d.role, t);

    lines.push(Line::from(vec![
        Span::styled(
            format!(" {badge} "),
            Style::default()
                .fg(t.bg)
                .bg(badge_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            d.code.clone().unwrap_or_else(|| d.kind.clone()),
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "   score {}  ·  lines {}:{}",
                d.score, d.line_start, d.line_end
            ),
            Style::default().fg(t.muted),
        ),
    ]));
    lines.push(Line::from(Span::styled(
        d.message.clone(),
        Style::default().fg(t.text).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(""));

    if let Some(loc) = &d.location {
        lines.push(kv_line("location ", loc.display(), t.accent, t));
    }
    if let Some(step) = &d.step {
        lines.push(kv_line("ci step  ", step.clone(), t.text, t));
    }
    if let Some(test) = &d.test_name {
        lines.push(kv_line("test     ", test.clone(), t.warn, t));
    }
    lines.push(kv_line(
        "rule     ",
        format!("{}.{} ({})", d.format_id, d.rule_id, d.fingerprint),
        t.muted,
        t,
    ));
    if d.occurrences.len() > 1 {
        let occ: Vec<String> = d
            .occurrences
            .iter()
            .take(12)
            .map(|n| n.to_string())
            .collect();
        lines.push(kv_line(
            "repeats  ",
            format!("x{} at lines {}", d.count, occ.join(", ")),
            t.warn,
            t,
        ));
    }
    if let Some(reason) = &d.causal_reason {
        lines.push(Line::from(""));
        lines.push(kv_line("cause    ", reason.clone(), t.cascade, t));
    }

    if let Some(hint) = &d.hint {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(
                "HINT ",
                Style::default().fg(t.hint).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("[{}] {}", hint.category, hint.summary),
                Style::default().fg(t.hint),
            ),
        ]));
        lines.push(Line::from(vec![
            Span::styled(
                "FIX  ",
                Style::default().fg(t.hint).add_modifier(Modifier::BOLD),
            ),
            Span::styled(hint.fix.clone(), Style::default().fg(t.text)),
        ]));
    }

    if let Some(repro) = d.repro_command.as_ref().or(report.repro_command.as_ref()) {
        lines.push(Line::from(""));
        lines.push(kv_line("repro    ", repro.clone(), t.hint, t));
    }

    if !d.stack_frames.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Stack Frames (user vs external)",
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        )));
        for f in d.stack_frames.iter().take(14) {
            let marker = if f.is_root_frame {
                Span::styled(
                    "▸ ROOT ",
                    Style::default().fg(t.root).add_modifier(Modifier::BOLD),
                )
            } else if f.is_external {
                Span::styled("  ext  ", Style::default().fg(t.border))
            } else {
                Span::styled("  usr  ", Style::default().fg(t.accent))
            };
            let style = if f.is_external {
                Style::default().fg(t.muted)
            } else {
                Style::default().fg(t.text)
            };
            let fn_part = f
                .function
                .as_deref()
                .map(|s| format!("{s}  "))
                .unwrap_or_default();
            lines.push(Line::from(vec![
                marker,
                Span::styled(format!("{fn_part}{}", f.location()), style),
            ]));
        }
    }

    if !d.notes.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Notes / Compiler Help",
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        )));
        for n in &d.notes {
            lines.push(Line::from(Span::styled(
                format!("  = {n}"),
                Style::default().fg(t.text),
            )));
        }
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Raw Block + Context",
        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
    )));
    for c in &d.context_before {
        lines.push(Line::from(Span::styled(
            format!("{:>5} | {}", c.line_no, c.text),
            Style::default().fg(t.muted),
        )));
    }
    for (offset, l) in d.raw_block.iter().enumerate() {
        lines.push(Line::from(Span::styled(
            format!("{:>5} > {}", d.line_start + offset, l),
            Style::default().fg(if offset == 0 { badge_color } else { t.text }),
        )));
    }
    for c in &d.context_after {
        lines.push(Line::from(Span::styled(
            format!("{:>5} | {}", c.line_no, c.text),
            Style::default().fg(t.muted),
        )));
    }

    lines
}

fn render_raw_tab(frame: &mut Frame<'_>, area: Rect, app: &App<'_>) {
    let t = app.theme;
    let vis = app.raw_visible_lines();
    let height = area.height.saturating_sub(2) as usize;
    let start = app.raw_scroll.min(vis.len().saturating_sub(1));
    let end = (start + height).min(vis.len());

    let lines: Vec<Line<'_>> = vis[start..end]
        .iter()
        .map(|l| {
            let gutter_color = match l.highlight {
                Some(Role::RootCause) => t.root,
                Some(Role::Secondary) => t.err,
                Some(Role::Cascade) => t.cascade,
                Some(Role::Warning) => t.warn,
                None if l.is_noise => t.border,
                None => t.muted,
            };
            let text_style = match l.highlight {
                Some(Role::RootCause) => Style::default().fg(t.root).add_modifier(Modifier::BOLD),
                Some(Role::Secondary) => Style::default().fg(t.err),
                Some(Role::Cascade) => Style::default().fg(t.cascade),
                Some(Role::Warning) => Style::default().fg(t.warn),
                None if l.is_noise => Style::default().fg(t.border),
                None => Style::default().fg(t.text),
            };
            let mark = if l.line_no == app.raw_selected_line {
                ">"
            } else {
                " "
            };
            Line::from(vec![
                Span::styled(
                    format!("{mark}{:>5} │ ", l.line_no),
                    Style::default().fg(gutter_color),
                ),
                Span::styled(l.text.clone(), text_style),
            ])
        })
        .collect();

    let title = format!(
        " Raw Log ({}/{} lines, noise {}) ",
        vis.len(),
        app.log.lines.len(),
        if app.hide_noise_in_raw {
            "hidden"
        } else {
            "shown"
        }
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.border_active))
        .style(Style::default().bg(t.surface))
        .title(Span::styled(title, Style::default().fg(t.text)));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_breakdown_tab(frame: &mut Frame<'_>, area: Rect, app: &App<'_>) {
    let t = app.theme;
    let r = app.report;
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);
    let left_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(cols[0]);
    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(cols[1]);

    render_bar_panel(
        frame,
        left_rows[0],
        " Errors by File ",
        &r.by_file,
        t.err,
        t,
    );
    render_bar_panel(
        frame,
        left_rows[1],
        " Errors by CI Step ",
        &r.by_step,
        t.accent,
        t,
    );
    render_bar_panel(
        frame,
        right_rows[0],
        " Errors by Category ",
        &r.by_category,
        t.warn,
        t,
    );

    let test_lines: Vec<Line<'_>> = if r.failing_tests.is_empty() {
        vec![Line::from(Span::styled(
            "No structured test failures extracted.",
            Style::default().fg(t.muted),
        ))]
    } else {
        r.failing_tests
            .iter()
            .take(15)
            .map(|ft| {
                let repro = ft
                    .repro_command
                    .as_deref()
                    .map(|c| format!("  -> {c}"))
                    .unwrap_or_default();
                Line::from(vec![
                    Span::styled("✗ ", Style::default().fg(t.root)),
                    Span::styled(ft.name.clone(), Style::default().fg(t.text)),
                    Span::styled(repro, Style::default().fg(t.hint)),
                ])
            })
            .collect()
    };
    let tests_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.border))
        .style(Style::default().bg(t.surface))
        .title(Span::styled(
            format!(" Failing Tests ({}) ", r.failing_tests.len()),
            Style::default().fg(t.text),
        ));
    frame.render_widget(
        Paragraph::new(test_lines)
            .block(tests_block)
            .wrap(Wrap { trim: false }),
        right_rows[1],
    );
}

fn render_bar_panel(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    items: &[crate::core::model::RollupItem],
    bar_color: Color,
    t: Theme,
) {
    let max_val = items.iter().map(|i| i.count).max().unwrap_or(1).max(1);
    let bar_width = 16usize;
    let label_max = area.width.saturating_sub(26) as usize;
    let lines: Vec<Line<'_>> = if items.is_empty() {
        vec![Line::from(Span::styled(
            "None",
            Style::default().fg(t.muted),
        ))]
    } else {
        items
            .iter()
            .take(12)
            .map(|it| {
                let filled = (it.count * bar_width).div_ceil(max_val);
                let filled = filled.clamp(1, bar_width);
                let empty = bar_width.saturating_sub(filled);
                Line::from(vec![
                    Span::styled(
                        format!("{:>3} ", it.count),
                        Style::default().fg(t.text).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("█".repeat(filled), Style::default().fg(bar_color)),
                    Span::styled("░".repeat(empty), Style::default().fg(t.border)),
                    Span::raw(" "),
                    Span::styled(
                        truncate_str(&it.label, label_max.max(12)),
                        Style::default().fg(t.text),
                    ),
                ])
            })
            .collect()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.border))
        .style(Style::default().bg(t.surface))
        .title(Span::styled(title.to_string(), Style::default().fg(t.text)));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_pipeline_tab(frame: &mut Frame<'_>, area: Rect, app: &App<'_>) {
    let t = app.theme;
    let r = app.report;
    let rows_split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(7), Constraint::Min(6)])
        .split(area);

    let funnel = vec![
        Line::from(vec![
            Span::styled("Input lines     : ", Style::default().fg(t.muted)),
            Span::styled(r.stats.total_lines.to_string(), Style::default().fg(t.text)),
            Span::styled("   Noise stripped : ", Style::default().fg(t.muted)),
            Span::styled(r.stats.noise_lines.to_string(), Style::default().fg(t.warn)),
            Span::styled("   Content lines : ", Style::default().fg(t.muted)),
            Span::styled(
                r.stats.content_lines.to_string(),
                Style::default().fg(t.accent),
            ),
        ]),
        Line::from(vec![
            Span::styled("Raw diagnostics : ", Style::default().fg(t.muted)),
            Span::styled(
                r.stats.raw_diagnostics.to_string(),
                Style::default().fg(t.text),
            ),
            Span::styled("   Unique (dedup) : ", Style::default().fg(t.muted)),
            Span::styled(
                r.stats.unique_diagnostics.to_string(),
                Style::default().fg(t.hint),
            ),
            Span::styled("   Signal cut    : ", Style::default().fg(t.muted)),
            Span::styled(
                format!("{:.1}%", r.stats.reduction_pct),
                Style::default().fg(t.hint).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Active format   : ", Style::default().fg(t.muted)),
            Span::styled(
                format!("{} ({})", r.detected_format_name, r.detected_format),
                Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   Envelope : ", Style::default().fg(t.muted)),
            Span::styled(
                r.envelope_format.as_deref().unwrap_or("none"),
                Style::default().fg(t.text),
            ),
        ]),
        Line::from(vec![
            Span::styled("Rule source     : ", Style::default().fg(t.muted)),
            Span::styled(
                format!(
                    "single-source TOML + {} upstream catalog entries (`logcut rules stats`)",
                    r.stats.catalog_entries
                ),
                Style::default().fg(t.text),
            ),
        ]),
    ];
    let funnel_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.border))
        .style(Style::default().bg(t.surface))
        .title(Span::styled(
            " Pipeline Summary ",
            Style::default().fg(t.accent),
        ));
    frame.render_widget(Paragraph::new(funnel).block(funnel_block), rows_split[0]);

    let table_rows: Vec<Row<'_>> = r
        .format_scores
        .iter()
        .map(|fs| {
            let status = if fs.selected { "ACTIVE" } else { "-" };
            let kind = if fs.envelope { "envelope" } else { "toolchain" };
            let style = if fs.selected {
                Style::default().fg(t.hint).add_modifier(Modifier::BOLD)
            } else if fs.score > 0 {
                Style::default().fg(t.text)
            } else {
                Style::default().fg(t.muted)
            };
            Row::new(vec![
                status.to_string(),
                fs.format_id.clone(),
                kind.to_string(),
                fs.score.to_string(),
                fs.matched_signatures.len().to_string(),
                fs.matched_signatures
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("  |  "),
            ])
            .style(style)
        })
        .collect();

    let table = Table::new(
        table_rows,
        [
            Constraint::Length(8),
            Constraint::Length(16),
            Constraint::Length(10),
            Constraint::Length(7),
            Constraint::Length(6),
            Constraint::Min(20),
        ],
    )
    .header(
        Row::new(vec![
            "State",
            "Format",
            "Kind",
            "Score",
            "Sigs",
            "Matched Signatures",
        ])
        .style(Style::default().fg(t.accent).add_modifier(Modifier::BOLD)),
    )
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(t.border_active))
            .style(Style::default().bg(t.surface))
            .title(Span::styled(
                " Format Detection Scores ",
                Style::default().fg(t.text),
            )),
    );
    frame.render_widget(table, rows_split[1]);
}

fn render_footer(frame: &mut Frame<'_>, area: Rect, app: &App<'_>) {
    let t = app.theme;
    let content = if let Some(msg) = &app.status_msg {
        Line::from(vec![
            Span::styled(" ● ", Style::default().fg(t.hint)),
            Span::styled(
                msg.clone(),
                Style::default().fg(t.hint).add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(" q", Style::default().fg(t.accent)),
            Span::styled(":quit  ", Style::default().fg(t.muted)),
            Span::styled("Tab/1-4", Style::default().fg(t.accent)),
            Span::styled(":views  ", Style::default().fg(t.muted)),
            Span::styled("j/k", Style::default().fg(t.accent)),
            Span::styled(":move  ", Style::default().fg(t.muted)),
            Span::styled("J/K", Style::default().fg(t.accent)),
            Span::styled(":scroll detail  ", Style::default().fg(t.muted)),
            Span::styled("/", Style::default().fg(t.accent)),
            Span::styled(":filter  ", Style::default().fg(t.muted)),
            Span::styled("Enter", Style::default().fg(t.accent)),
            Span::styled(":raw  ", Style::default().fg(t.muted)),
            Span::styled("c/w/d/n", Style::default().fg(t.accent)),
            Span::styled(":toggles  ", Style::default().fg(t.muted)),
            Span::styled("y", Style::default().fg(t.accent)),
            Span::styled(":copy  ", Style::default().fg(t.muted)),
            Span::styled("e", Style::default().fg(t.accent)),
            Span::styled(":export md  ", Style::default().fg(t.muted)),
            Span::styled("?", Style::default().fg(t.accent)),
            Span::styled(":help", Style::default().fg(t.muted)),
        ])
    };
    frame.render_widget(
        Paragraph::new(content).style(Style::default().bg(t.bg)),
        area,
    );
}

fn render_help_modal(frame: &mut Frame<'_>, area: Rect, t: Theme) {
    let w = 58.min(area.width.saturating_sub(4));
    let h = 16.min(area.height.saturating_sub(4));
    let popup = Rect::new(
        area.x + (area.width.saturating_sub(w)) / 2,
        area.y + (area.height.saturating_sub(h)) / 2,
        w,
        h,
    );
    let lines = vec![
        Line::from(Span::styled(
            "Navigation",
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        )),
        Line::from("  1-4 / Tab / Shift-Tab   Switch dashboard view"),
        Line::from("  j/k, ↑/↓, PgUp/PgDn     Move list or scroll raw log"),
        Line::from("  g / G                   Jump top / bottom"),
        Line::from("  J / K                   Scroll Deep Inspector pane"),
        Line::from("  Enter                   Jump to line in Raw Log tab"),
        Line::from(""),
        Line::from(Span::styled(
            "Filters & Actions",
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        )),
        Line::from("  /                       Live substring filter"),
        Line::from("  c / w / d / n           Cascades / Warnings / Dedup / Raw noise"),
        Line::from("  s                       Cycle sort (rank / line / count)"),
        Line::from("  y                       Copy selected diagnostic (OSC 52)"),
        Line::from("  e                       Export Markdown to logcut-report.md"),
        Line::from("  ? / Esc / q             Close help / quit"),
    ];
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(t.accent))
                .style(Style::default().bg(t.surface).fg(t.text))
                .title(" logcut Keybindings "),
        ),
        popup,
    );
}

fn kv_line(key: &'static str, val: String, val_color: Color, t: Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(key, Style::default().fg(t.muted)),
        Span::styled(val, Style::default().fg(val_color)),
    ])
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Tiny RFC 4648 base64 encoder for OSC 52 clipboard escapes (avoids extra crate dependency).
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) & 63] as char);
        out.push(TABLE[(n >> 12) & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n & 63] as char
        } else {
            '='
        });
    }
    out
}
