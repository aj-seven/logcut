use crate::core::model::Role;
use ratatui::style::Color;

/// Refined dark slate theme (single source of TUI visual tokens).
#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Color,
    pub surface: Color,
    pub border: Color,
    pub border_active: Color,
    pub text: Color,
    pub muted: Color,
    pub root: Color,
    pub err: Color,
    pub warn: Color,
    pub cascade: Color,
    pub accent: Color,
    pub hint: Color,
    pub selected_bg: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            bg: Color::Rgb(15, 19, 28),
            surface: Color::Rgb(21, 27, 39),
            border: Color::Rgb(54, 65, 86),
            border_active: Color::Rgb(96, 165, 250),
            text: Color::Rgb(226, 232, 240),
            muted: Color::Rgb(126, 139, 162),
            root: Color::Rgb(248, 81, 73),
            err: Color::Rgb(251, 146, 108),
            warn: Color::Rgb(234, 179, 8),
            cascade: Color::Rgb(167, 139, 250),
            accent: Color::Rgb(96, 165, 250),
            hint: Color::Rgb(52, 211, 153),
            selected_bg: Color::Rgb(34, 46, 68),
        }
    }
}

pub fn role_style(role: Role, t: Theme) -> (&'static str, Color) {
    match role {
        Role::RootCause => ("ROOT", t.root),
        Role::Secondary => ("ERR ", t.err),
        Role::Cascade => ("CASC", t.cascade),
        Role::Warning => ("WARN", t.warn),
    }
}
