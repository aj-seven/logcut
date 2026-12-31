# logcut

When `cargo test`, `next build`, `pytest`, `go test`, `dotnet build`, or GitHub Actions fails, you usually get hundreds of noisy lines and end up digging past wrapper messages like `npm ERR! command failed`, `make: *** Error 1`, or `Process completed with exit code 101`.

`logcut` strips the noise and shows the actual error, the file and line in your code, any related hint, and a command to reproduce it. No LLM calls, no API keys, no network needed at runtime.

![logcut TUI screenshot](assets/screenshot.png)

## What it does

- Cleans ANSI colors, `\r` progress overwrites, and GitHub Actions timestamps / `##[group]` headers while keeping original line numbers and step names.
- Detects both an outer CI wrapper (GitHub Actions) and the inner tool (`rust`, `typescript`, `python`, `go`, `docker`, `jvm`, `c_cpp`, `swift`, `csharp`, `dart`, `ruby`, `php`, `elixir`, `zig`, `shell`, or `generic`).
- Captures multi-line errors, error codes, failing tests, and stack traces, picking your own code over `node_modules/`, `site-packages/`, `/rustc/`, or stdlib frames.
- Pushes wrapper/summary lines down as cascades and promotes the deepest `Caused by:` in Java/JVM stack traces.
- Collapses repeated identical errors (`x2`, `x5`, ...) and looks up codes in 16 bundled TOML catalogs (31,947 entries from permissive upstream sources — see [rules/SOURCES.md](rules/SOURCES.md)).
- Prints bordered terminal cards by default, plus `--compact`, `--md`, `--json`, and an interactive `--tui` built with Ratatui.

## Install / build

```sh
cargo build --release
# binary: target/release/logcut

# or install into ~/.cargo/bin
cargo install --path .
```

## Usage

```sh
# Pipe any command
cargo test 2>&1 | logcut
npm run build 2>&1 | logcut --md
pytest 2>&1 | logcut --json

# Run a command directly (captures stdout + stderr and keeps its exit code)
logcut exec -- cargo test --workspace

# Read a saved log file
logcut build.log
logcut build.log --compact
logcut build.log --all        # include cascades and warnings
logcut build.log --no-dedup   # show every repeated error

# Interactive terminal UI (4 tabs: Diagnostics, Raw Log, Breakdown, Pipeline)
logcut build.log --tui

# Pull the latest failed GitHub Actions run (needs `gh` CLI)
logcut gh
logcut gh 123456789 --tui
```

## Offline code lookup

All 31,947 error, lint, SQLSTATE, errno, TLS, HTTP, gRPC, and exit codes are compiled straight into the binary so lookups are instant and offline:

```sh
logcut rules stats
logcut rules list
logcut rules validate

logcut rules lookup TS2322
logcut rules lookup NG0200
logcut rules lookup E0382
logcut rules lookup clippy::unwrap_used
logcut rules lookup F401
logcut rules lookup 23505
logcut rules lookup EXIT_137

logcut rules search "timeout" -n 10
logcut rules search "hydration" -n 10
```

You can also export and tweak rules without recompiling:

```sh
logcut rules dump > my-rules.toml
logcut rules dump-catalog rust > rust.toml
logcut --rules my-rules.toml --catalog rust.toml build.log
```

## Supported languages & frameworks

Grammar packs in `rules/rules.toml` (17):
GitHub Actions, Rust/Cargo, TypeScript/JS/Node/Vitest/Jest/Vite, Python/pytest/Ruff/Mypy, Go, Docker/BuildKit, Java/Kotlin/Gradle/Maven, C/C++/Make/CMake, Swift, C#/.NET/ASP.NET/MSBuild, Dart/Flutter, Ruby/Rails/RSpec/RuboCop, PHP/Composer/Laravel/Symfony, Elixir/Mix/Phoenix, Zig, Shell/Bash/ShellCheck, and a generic fallback.

Web frameworks covered in rules and catalogs:
React, Next.js, Angular (`NG0xxx`), Vue 3, Nuxt, Svelte 5 / SvelteKit, Django checks, Rails, Laravel/Symfony, Phoenix, ASP.NET Core, and Flutter.

Catalog licensing note: everything in `rules/catalog/` comes from permissive upstream sources (MIT, Apache-2.0, BSD, PostgreSQL, curl, Public Domain). Copyleft/non-permissive sources (MariaDB GPL-2.0, GCC GPL-3.0, ShellCheck GPL-3.0, Pylint GPL-2.0, Checkstyle LGPL-2.1, MongoDB SSPL) were skipped on purpose.

## TUI keys

| Key | What it does |
|---|---|
| `1`–`4` / `Tab` / `Shift-Tab` | Switch tabs (Diagnostics, Raw Log, Breakdown, Pipeline) |
| `j` / `k` / `↑` / `↓` / `PgUp` / `PgDn` | Move list or scroll raw log |
| `J` / `K` | Scroll the details pane |
| `/` | Filter diagnostics |
| `Enter` | Jump to that line in Raw Log |
| `c` / `w` / `d` / `n` | Toggle cascades / warnings / dedup / raw noise |
| `s` | Cycle sort (`rank`, `line`, `count`) |
| `y` | Copy selected error (OSC 52) |
| `e` | Write Markdown summary to `logcut-report.md` |
| `?` / `q` / `Esc` | Help / quit |

## GitHub Actions PR summary

You can call [`.github/workflows/logcut-pr.yml`](.github/workflows/logcut-pr.yml) from your CI workflow when a job fails to write a summary to `$GITHUB_STEP_SUMMARY` and optionally comment on the PR:

```yaml
jobs:
  summarize:
    if: failure()
    uses: ./.github/workflows/logcut-pr.yml
    with:
      log_path: build.log
      post_pr_comment: true
    permissions:
      contents: read
      pull-requests: write
```

## Layout

```text
build.rs                # compiles rules/catalog/*.toml into a sorted static table
rules/rules.toml        # grammar packs, cascades, stack rules, repro templates, hints
rules/catalog/*.toml    # 16 per-language / per-topic code lookup files
rules/SOURCES.md        # upstream URLs and licenses
scripts/build_catalog.py
src/
  main.rs               # CLI entrypoint and `rules` subcommand output
  cli.rs                # clap flags
  core/                 # model, normalize, rules, catalog, analyze
  io/                   # input reading, boxfmt tables/cards, plain/compact/md/json renderers
  ui/                   # ratatui TUI (theme.rs + app.rs)
tests/
  fixtures/             # 16 redacted sample logs
  integration.rs
```

## License

MIT. See [LICENSE](LICENSE). For adding rules or fixing parser issues, see [CONTRIBUTING.md](CONTRIBUTING.md).
