use crossterm::terminal;

/// Terminal color palette (matches `ui::theme::Theme`).
pub struct Ansi {
    pub enabled: bool,
}

impl Ansi {
    pub const BORDER_DIM: &'static str = "38;5;240";
    pub const BORDER_ROOT: &'static str = "38;5;203";
    pub const BORDER_ERR: &'static str = "38;5;209";
    pub const BORDER_CASC: &'static str = "38;5;141";
    pub const BORDER_WARN: &'static str = "38;5;221";
    pub const BORDER_ACCENT: &'static str = "38;5;75";
    pub const BORDER_OK: &'static str = "38;5;78";

    pub const BOLD: &'static str = "1";
    pub const DIM: &'static str = "2";
    pub const TEXT: &'static str = "38;5;252";
    pub const MUTED: &'static str = "38;5;245";
    pub const ACCENT: &'static str = "38;5;75";
    pub const ROOT_TEXT: &'static str = "1;38;5;203";
    pub const ROOT_BADGE: &'static str = "1;38;5;16;48;5;203";
    pub const ERR_BADGE: &'static str = "1;38;5;16;48;5;209";
    pub const CASC_BADGE: &'static str = "1;38;5;16;48;5;141";
    pub const WARN_BADGE: &'static str = "1;38;5;16;48;5;221";
    pub const OK: &'static str = "38;5;78";
    pub const WARN: &'static str = "38;5;221";
    pub const CASC: &'static str = "38;5;141";

    pub fn paint(&self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
}

/// Detects usable terminal width, clamped cleanly for readability.
pub fn terminal_width() -> usize {
    terminal::size()
        .map(|(w, _)| (w as usize).clamp(72, 118))
        .unwrap_or(104)
}

/// Counts visible terminal columns, skipping ANSI SGR escape sequences.
pub fn visible_width(s: &str) -> usize {
    let mut width = 0usize;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for ec in chars.by_ref() {
                if ('@'..='~').contains(&ec) {
                    break;
                }
            }
            continue;
        }
        width += char_width(c);
    }
    width
}

fn char_width(c: char) -> usize {
    match c {
        '\0'..='\x1f' | '\x7f' => 0,
        _ if ('\u{2500}'..='\u{259f}').contains(&c) => 1, // box drawing & block elements
        _ => 1,
    }
}

/// Truncates plain text to fit within `max_cols` visible columns, appending `…` if cut.
pub fn truncate_plain(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_cols {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_cols.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Word-wraps plain text to lines of at most `max_cols` characters (splits extra-long tokens if needed).
pub fn wrap_plain(text: &str, max_cols: usize) -> Vec<String> {
    let max_cols = max_cols.max(8);
    let mut lines = Vec::new();
    for para in text.split('\n') {
        if para.trim().is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let wlen = word.chars().count();
            if !cur.is_empty() && cur.chars().count() + 1 + wlen <= max_cols {
                cur.push(' ');
                cur.push_str(word);
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            if wlen <= max_cols {
                cur.push_str(word);
            } else {
                let chars: Vec<char> = word.chars().collect();
                let mut chunks = chars.chunks(max_cols).peekable();
                while let Some(chunk) = chunks.next() {
                    if chunks.peek().is_none() {
                        cur = chunk.iter().collect();
                    } else {
                        lines.push(chunk.iter().collect());
                    }
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Keeps leading indentation when wrapping code/log lines on word boundaries.
pub fn wrap_preserve_indent(line: &str, max_cols: usize) -> Vec<String> {
    let expanded = line.replace('\t', "  ");
    if expanded.chars().count() <= max_cols {
        return vec![expanded];
    }
    let indent_len = expanded
        .chars()
        .take_while(|c| c.is_whitespace())
        .count()
        .min(max_cols / 3);
    let indent: String = expanded.chars().take(indent_len).collect();
    let avail = max_cols.saturating_sub(indent_len).max(8);
    wrap_plain(expanded.trim_start(), avail)
        .into_iter()
        .map(|seg| format!("{indent}{seg}"))
        .collect()
}

/// Column definition for `BoxFmt::table`.
pub struct Column<'a> {
    pub header: &'a str,
    pub width: usize,
    pub right: bool,
}

/// Rounded Unicode card/table renderer (single source for all CLI views).
pub struct BoxFmt {
    pub ansi: Ansi,
    pub width: usize,
}

impl BoxFmt {
    pub fn new(color: bool, width: usize) -> Self {
        Self {
            ansi: Ansi { enabled: color },
            width: width.max(48),
        }
    }

    pub fn inner_width(&self) -> usize {
        // Accounts for `│ ` (2) and ` │` (2)
        self.width.saturating_sub(4)
    }

    pub fn card_top(&self, left: &str, right: &str, border: &str) -> String {
        let l_vis = visible_width(left);
        let r_vis = visible_width(right);
        let dash_budget = self.width.saturating_sub(2); // ╭ and ╮
        let left_part = if l_vis > 0 {
            format!("─ {left} ")
        } else {
            String::new()
        };
        let right_part = if r_vis > 0 {
            format!(" {right} ─")
        } else {
            String::new()
        };
        let used = visible_width(&left_part) + visible_width(&right_part);
        let fill = dash_budget.saturating_sub(used);
        format!(
            "{}{}{}{}{}",
            self.ansi.paint(border, "╭"),
            self.ansi.paint(border, if l_vis > 0 { "─ " } else { "" }),
            left,
            self.ansi.paint(
                border,
                &format!(
                    "{}{}{}",
                    if l_vis > 0 { " " } else { "" },
                    "─".repeat(fill),
                    if r_vis > 0 { " " } else { "" }
                ),
            ),
            if r_vis > 0 {
                format!("{right}{}", self.ansi.paint(border, " ─╮"))
            } else {
                self.ansi.paint(border, "╮")
            }
        )
    }

    pub fn card_divider(&self, border: &str) -> String {
        self.ansi.paint(
            border,
            &format!("├{}┤", "─".repeat(self.width.saturating_sub(2))),
        )
    }

    pub fn card_bottom(&self, border: &str) -> String {
        self.ansi.paint(
            border,
            &format!("╰{}╯", "─".repeat(self.width.saturating_sub(2))),
        )
    }

    pub fn card_row(&self, content: &str, border: &str) -> String {
        let inner = self.inner_width();
        let vis = visible_width(content);
        let pad = inner.saturating_sub(vis);
        format!(
            "{} {content}{} {}",
            self.ansi.paint(border, "│"),
            " ".repeat(pad),
            self.ansi.paint(border, "│")
        )
    }

    /// Renders a wrapped key-value block inside a card (`label` is aligned left).
    pub fn card_kv(
        &self,
        label: &str,
        label_width: usize,
        value: &str,
        label_color: &str,
        value_color: &str,
        border: &str,
    ) -> Vec<String> {
        let avail = self.inner_width().saturating_sub(label_width + 2);
        let wrapped = wrap_plain(value, avail);
        let mut out = Vec::with_capacity(wrapped.len());
        for (i, seg) in wrapped.into_iter().enumerate() {
            let lbl = if i == 0 {
                format!("{label:<label_width$}")
            } else {
                " ".repeat(label_width)
            };
            let content = format!(
                "{}  {}",
                self.ansi.paint(label_color, &lbl),
                self.ansi.paint(value_color, &seg)
            );
            out.push(self.card_row(&content, border));
        }
        out
    }

    /// Renders a bordered table with wrapped final column and right-aligned optional numeric cols.
    pub fn table(
        &self,
        title: &str,
        subtitle: &str,
        columns: &[Column<'_>],
        rows: &[Vec<(String, &'static str)>],
        footer: Option<&str>,
    ) -> String {
        let border = Ansi::BORDER_DIM;
        let ncols = columns.len();
        let mut out = String::new();

        // Ensure table is always wide enough for its title + subtitle (never overflows top border!).
        let min_inner = visible_width(title) + visible_width(subtitle) + 6;
        let mut widths: Vec<usize> = columns.iter().map(|c| c.width).collect();
        let mut total_inner: usize = widths.iter().sum::<usize>() + (ncols.saturating_sub(1)) * 3;
        if total_inner < min_inner {
            let extra = min_inner - total_inner;
            if let Some(last_w) = widths.last_mut() {
                *last_w += extra;
            }
            total_inner += extra;
        }
        let box_w = total_inner + 4;
        let sub_fmt = BoxFmt {
            ansi: Ansi {
                enabled: self.ansi.enabled,
            },
            width: box_w,
        };

        out.push_str(&sub_fmt.card_top(
            &self.ansi.paint(Ansi::ACCENT, title),
            &self.ansi.paint(Ansi::MUTED, subtitle),
            border,
        ));
        out.push('\n');

        // Header row
        let mut hdr_cells = Vec::with_capacity(ncols);
        for (i, col) in columns.iter().enumerate() {
            let raw = if col.right {
                format!("{:>w$}", col.header, w = widths[i])
            } else {
                format!("{:<w$}", col.header, w = widths[i])
            };
            hdr_cells.push(self.ansi.paint(Ansi::BOLD, &raw));
        }
        let sep = self.ansi.paint(border, " │ ");
        out.push_str(&sub_fmt.card_row(&hdr_cells.join(&sep), border));
        out.push('\n');

        // Header separator with T-junctions
        let mid_rule: Vec<String> = widths.iter().map(|&w| "─".repeat(w)).collect();
        out.push_str(
            &self
                .ansi
                .paint(border, &format!("├─{}─┤", mid_rule.join("─┼─"))),
        );
        out.push('\n');

        // Data rows (last column wraps cleanly inside its column cell!)
        let last = ncols - 1;
        for row in rows {
            let wrapped_last = wrap_plain(&row[last].0, widths[last]);
            for (li, seg) in wrapped_last.iter().enumerate() {
                let mut cells = Vec::with_capacity(ncols);
                for (ci, col) in columns.iter().enumerate() {
                    let (raw_txt, color) = if ci == last {
                        (seg.clone(), row[ci].1)
                    } else if li == 0 {
                        (truncate_plain(&row[ci].0, widths[ci]), row[ci].1)
                    } else {
                        (String::new(), Ansi::TEXT)
                    };
                    let vis = visible_width(&raw_txt);
                    let pad = widths[ci].saturating_sub(vis);
                    let aligned = if col.right {
                        format!("{}{raw_txt}", " ".repeat(pad))
                    } else {
                        format!("{raw_txt}{}", " ".repeat(pad))
                    };
                    cells.push(self.ansi.paint(color, &aligned));
                }
                out.push_str(&sub_fmt.card_row(&cells.join(&sep), border));
                out.push('\n');
            }
        }

        if let Some(foot) = footer {
            out.push_str(
                &self
                    .ansi
                    .paint(border, &format!("├─{}─┤", mid_rule.join("─┴─"))),
            );
            out.push('\n');
            out.push_str(&sub_fmt.card_row(&self.ansi.paint(Ansi::MUTED, foot), border));
            out.push('\n');
            out.push_str(&sub_fmt.card_bottom(border));
            out.push('\n');
        } else {
            out.push_str(
                &self
                    .ansi
                    .paint(border, &format!("╰─{}─╯", mid_rule.join("─┴─"))),
            );
            out.push('\n');
        }

        out
    }
}
