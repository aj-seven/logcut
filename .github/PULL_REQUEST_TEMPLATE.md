## Summary

<!-- What changed and why? Link related issue: Fixes #123 -->

## Change Type

- [ ] Bug fix (`core/`, `io/`, `ui/`)
- [ ] Structural rule pack update (`rules/rules.toml`)
- [ ] Upstream catalog addition/update (`rules/catalog/*.toml` + `rules/SOURCES.md`)
- [ ] TUI polish (`src/ui/`)
- [ ] Docs / CI / tooling

## Single-Source & Rule Quality Checklist

- [ ] No duplicated parsing/scoring logic across CLI, Markdown, JSON, or TUI (everything reads `AnalysisReport`).
- [ ] Regexes contain **no lookaheads/backreferences** (use `exclude_pattern` / `end_pattern` for linear-time safety).
- [ ] Any new catalog entries come from an **official, permissively licensed** upstream source (MIT / Apache-2.0 / BSD / PostgreSQL / Public Domain) — **no GPL/LGPL/SSPL text** and **no synthetic filler**.
- [ ] `rules/SOURCES.md` updated if upstream sources changed.
- [ ] Added a redacted fixture log in `tests/fixtures/` + assertions in `tests/integration.rs`.

## Verification Evidence

Paste command results confirming:

- [ ] `cargo fmt --check`
- [ ] `cargo test`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo run -- rules validate`
- [ ] `cargo run -- rules stats`
