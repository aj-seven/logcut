# Contributing to logcut

Thanks for helping out. The goal here is simple: keep logcut fast, readable, and easy to extend without piling on dependencies or boilerplate.

## Where things live

- `src/core/` — Parsing, rule loading, catalog lookup, and error ranking. No printing or terminal UI here.
- `src/io/` — Reading logs (`stdin`, files, `exec`, `gh`) and rendering output (`plain`, `compact`, `md`, `json`, plus the shared box/table helper in `boxfmt.rs`).
- `src/ui/` — Interactive Ratatui TUI (`theme.rs` and `app.rs`). Reads `AnalysisReport` and `NormalizedLog` directly.
- `rules/rules.toml` — Grammar packs, noise filters, cascade patterns, stack frame rules, repro commands, and hints.
- `rules/catalog/*.toml` — Per-language and cross-tool code lookup tables, compiled into the binary by `build.rs`.
- `scripts/build_catalog.py` — Script used to fetch and rebuild the upstream catalog files.
- `tests/fixtures/` — Small redacted log samples tested by `tests/integration.rs`.

## Guidelines for rule & catalog PRs

1. Keep parsing logic in `rules/rules.toml`. Don't add language-specific `if` branches inside `src/io/render.rs` or `src/ui/app.rs`.
2. Permissive licenses only for `rules/catalog/*.toml` (MIT, Apache-2.0, BSD, PostgreSQL, curl, Public Domain). Log the source and license in `rules/SOURCES.md`. Do not paste GPL, LGPL, or SSPL text.
3. Only add real codes from official sources. No filler entries.
4. Rust's `regex` crate doesn't support lookaheads or backreferences. Use `exclude_pattern` and `end_pattern` instead.
5. Add a small redacted fixture under `tests/fixtures/` and an assertion in `tests/integration.rs`.

## Checks before opening a PR

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo run -- rules validate
cargo run -- rules stats
cargo test
```
