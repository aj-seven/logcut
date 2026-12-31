use logcut::core::analyze::{AnalyzeConfig, analyze};
use logcut::core::catalog::Catalog;
use logcut::core::model::Role;
use logcut::core::normalize::normalize_input;
use logcut::core::rules::CompiledRuleSet;
use logcut::io::render::{
    RenderConfig, render_compact, render_json, render_markdown, render_plain,
};
use logcut::ui::{ActiveTab, App, render_app_frame};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn run_fixture(
    name: &str,
    content: &str,
) -> (
    logcut::core::model::AnalysisReport,
    logcut::core::model::NormalizedLog,
) {
    let rules = CompiledRuleSet::load_builtin().expect("builtin rules compile");
    let catalog = Catalog::builtin();
    let mut log = normalize_input(content);
    let report = analyze(
        &mut log,
        &rules,
        &catalog,
        &AnalyzeConfig {
            source_label: name.into(),
            forced_format: "auto".into(),
            command: None,
            exit_code: None,
            duration_ms: None,
            context_lines: 2,
        },
    )
    .expect("analysis succeeds");
    (report, log)
}

#[test]
fn builtin_rules_are_valid_and_rich() {
    let rules = CompiledRuleSet::load_builtin().unwrap();
    let s = rules.summary();
    assert_eq!(s.schema_version, 1);
    assert!(
        s.format_count >= 17,
        "expected >= 17 formats, got {}",
        s.format_count
    );
    assert!(
        s.total_rules >= 50,
        "expected >= 50 rules, got {}",
        s.total_rules
    );
    assert!(
        s.total_hints >= 25,
        "expected >= 25 hints, got {}",
        s.total_hints
    );
}

#[test]
fn rust_cargo_dedups_e0382_and_demotes_cascade() {
    let raw = include_str!("fixtures/rust_cargo.log");
    let (report, _) = run_fixture("rust_cargo.log", raw);
    assert_eq!(report.detected_format, "rust");
    let root = report.primary_root().expect("has root cause");
    assert_eq!(root.code.as_deref(), Some("E0382"));
    assert_eq!(
        root.location.as_ref().map(|l| l.file.as_str()),
        Some("src/server.rs")
    );
    assert!(
        root.hint
            .as_ref()
            .is_some_and(|h| h.category == "borrow_checker")
    );
    let e0382_dedup = report
        .dedup_diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("E0382"))
        .expect("e0382 in dedup");
    assert_eq!(e0382_dedup.count, 2);
    assert!(report.stats.cascades >= 1);
}

#[test]
fn gh_actions_unwraps_rust_inner_format_and_step() {
    let raw = include_str!("fixtures/gh_actions_rust.log");
    let (report, log) = run_fixture("gh_actions_rust.log", raw);
    assert!(log.has_gh_envelope);
    assert_eq!(report.detected_format, "rust");
    assert_eq!(report.envelope_format.as_deref(), Some("GitHub Actions"));
    assert_eq!(report.exit_code, Some(101));
    let root = report.primary_root().expect("has root");
    assert_eq!(root.role, Role::RootCause);
    assert_eq!(root.step.as_deref(), Some("Run cargo test --workspace"));
    assert_eq!(
        root.location.as_ref().map(|l| l.file.as_str()),
        Some("src/ledger.rs")
    );
    assert!(
        report
            .repro_command
            .as_deref()
            .is_some_and(|c| c.contains("rejects_negative_charge"))
    );
}

#[test]
fn typescript_tsc_detects_and_attaches_hints_demoting_npm_cascade() {
    let (report, _) = run_fixture(
        "typescript_tsc.log",
        include_str!("fixtures/typescript_tsc.log"),
    );
    assert_eq!(report.detected_format, "typescript");
    assert_eq!(
        report.primary_root().unwrap().code.as_deref(),
        Some("TS2322")
    );
    assert!(report.primary_root().unwrap().hint.is_some());
    assert!(report.stats.cascades >= 1);
}

#[test]
fn python_pytest_picks_innermost_user_frame_skipping_site_packages() {
    let (report, _) = run_fixture(
        "python_pytest.log",
        include_str!("fixtures/python_pytest.log"),
    );
    assert_eq!(report.detected_format, "python");
    let root = report.primary_root().unwrap();
    assert_eq!(root.code.as_deref(), Some("ValueError"));
    assert!(
        root.location
            .as_ref()
            .unwrap()
            .file
            .ends_with("app/billing.py")
    );
    assert!(
        report
            .repro_command
            .as_deref()
            .is_some_and(|c| c.contains("pytest tests/test_billing.py::test_refund_math"))
    );
}

#[test]
fn go_test_panic_skips_stdlib_frame() {
    let (report, _) = run_fixture(
        "go_test_panic.log",
        include_str!("fixtures/go_test_panic.log"),
    );
    assert_eq!(report.detected_format, "go");
    let root = report.primary_root().unwrap();
    assert!(root.message.contains("nil pointer dereference"));
    assert!(root.hint.as_ref().is_some_and(|h| h.id == "go_nil_deref"));
    assert!(root.location.as_ref().unwrap().file.contains("webhook.go"));
}

#[test]
fn docker_buildkit_detects_apt_error_and_demotes_failed_to_solve() {
    let (report, _) = run_fixture(
        "docker_buildkit.log",
        include_str!("fixtures/docker_buildkit.log"),
    );
    assert_eq!(report.detected_format, "docker");
    assert!(
        report
            .primary_root()
            .unwrap()
            .hint
            .as_ref()
            .is_some_and(|h| h.id == "docker_apt_locate")
    );
    assert!(report.stats.cascades >= 1);
}

#[test]
fn java_gradle_promotes_deepest_caused_by_as_root_cause() {
    let (report, _) = run_fixture("java_gradle.log", include_str!("fixtures/java_gradle.log"));
    assert_eq!(report.detected_format, "jvm");
    let root = report.primary_root().unwrap();
    assert_eq!(root.code.as_deref(), Some("java.lang.NullPointerException"));
    assert!(
        root.causal_reason
            .as_deref()
            .is_some_and(|r| r.contains("Deepest"))
    );
    assert!(root.hint.as_ref().is_some_and(|h| h.id == "jvm_npe"));
}

#[test]
fn c_make_gcc_demotes_make_error() {
    let (report, _) = run_fixture("c_make_gcc.log", include_str!("fixtures/c_make_gcc.log"));
    assert_eq!(report.detected_format, "c_cpp");
    assert!(report.primary_root().unwrap().message.contains("z_stream"));
    assert!(report.stats.cascades >= 1);
}

#[test]
fn web_frameworks_and_additional_languages_detect_cleanly() {
    let (next, _) = run_fixture(
        "nextjs_react.log",
        include_str!("fixtures/nextjs_react.log"),
    );
    assert_eq!(next.detected_format, "typescript");
    let next_root = next.primary_root().unwrap();
    assert!(next_root.message.starts_with("Hydration failed"));
    assert!(
        next_root
            .hint
            .as_ref()
            .is_some_and(|h| h.id == "react_hydration")
    );

    let (ng, _) = run_fixture("angular_ng.log", include_str!("fixtures/angular_ng.log"));
    let ng_root = ng.primary_root().unwrap();
    assert_eq!(ng_root.code.as_deref(), Some("NG0200"));
    assert!(
        ng_root
            .location
            .as_ref()
            .is_some_and(|l| l.file == "src/app/auth.service.ts"),
        "expected user file src/app/auth.service.ts, got {:?}",
        ng_root.location
    );
    assert!(
        ng_root
            .hint
            .as_ref()
            .is_some_and(|h| h.category == "angular")
    );

    let (swift, _) = run_fixture(
        "swift_compiler.log",
        include_str!("fixtures/swift_compiler.log"),
    );
    assert_eq!(swift.detected_format, "swift");
    assert!(swift.stats.cascades >= 1);

    let (cs, _) = run_fixture(
        "csharp_dotnet.log",
        include_str!("fixtures/csharp_dotnet.log"),
    );
    assert_eq!(cs.detected_format, "csharp");
    assert_eq!(cs.primary_root().unwrap().code.as_deref(), Some("CS0103"));
    assert!(cs.stats.cascades >= 1);

    let (dart, _) = run_fixture(
        "dart_flutter.log",
        include_str!("fixtures/dart_flutter.log"),
    );
    assert_eq!(dart.detected_format, "dart");
    assert_eq!(
        dart.primary_root().unwrap().code.as_deref(),
        Some("undefined_identifier")
    );

    let (ruby, _) = run_fixture("ruby_rails.log", include_str!("fixtures/ruby_rails.log"));
    assert_eq!(ruby.detected_format, "ruby");
    assert!(ruby.stats.cascades >= 1);

    let (php, _) = run_fixture("php_laravel.log", include_str!("fixtures/php_laravel.log"));
    assert_eq!(php.detected_format, "php");
    assert!(php.stats.cascades >= 1);

    let (ex, _) = run_fixture(
        "elixir_phoenix.log",
        include_str!("fixtures/elixir_phoenix.log"),
    );
    assert_eq!(ex.detected_format, "elixir");
    assert_eq!(
        ex.primary_root().unwrap().code.as_deref(),
        Some("MatchError")
    );
    assert!(
        ex.primary_root()
            .unwrap()
            .hint
            .as_ref()
            .is_some_and(|h| h.category == "elixir")
    );
}

#[test]
fn all_renderers_produce_clean_output() {
    let (report, _) = run_fixture(
        "gh_actions_rust.log",
        include_str!("fixtures/gh_actions_rust.log"),
    );
    let cfg = RenderConfig {
        color: false,
        dedup: true,
        show_warnings: false,
        show_cascades: false,
        max_items: 10,
    };
    assert!(render_plain(&report, &cfg).contains("ROOT"));
    assert!(render_compact(&report, &cfg).contains("src/ledger.rs:84:9"));
    assert!(render_markdown(&report, &cfg).contains("## logcut Failure Summary"));
    let json = render_json(&report).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["detected_format"], "rust");
}

#[test]
fn tui_renders_all_four_tabs_without_panicking() {
    let (report, log) = run_fixture(
        "gh_actions_rust.log",
        include_str!("fixtures/gh_actions_rust.log"),
    );
    let mut app = App::new(&report, &log, true, false, false);
    let backend = TestBackend::new(120, 34);
    let mut terminal = Terminal::new(backend).unwrap();

    for tab in [
        ActiveTab::Diagnostics,
        ActiveTab::RawLog,
        ActiveTab::Breakdown,
        ActiveTab::Pipeline,
    ] {
        app.tab = tab;
        terminal.draw(|f| render_app_frame(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer();
        let flat: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(flat.contains("logcut"), "missing header on tab {tab:?}");
    }
}

#[test]
fn normalizer_strips_ansi_and_collapses_carriage_returns() {
    let raw = "progress 10%\rprogress 100%\n\x1b[31merror[E0308]\x1b[0m: mismatched types\n";
    let norm = normalize_input(raw);
    assert_eq!(norm.lines.len(), 2);
    assert_eq!(norm.lines[0].text, "progress 100%");
    assert_eq!(norm.lines[1].text, "error[E0308]: mismatched types");
}

#[test]
fn catalog_has_over_31000_real_entries_and_resolves_across_ecosystems() {
    let cat = Catalog::builtin();
    assert!(
        cat.total_entries() >= 31_000,
        "expected >= 31,000 upstream catalog entries, got {}",
        cat.total_entries()
    );

    assert!(cat.lookup("typescript", "TS2322").is_some());
    assert!(cat.lookup("typescript", "REACT_130").is_some());
    assert!(cat.lookup("typescript", "NG0200").is_some());
    assert!(
        cat.lookup("typescript", "next:react-hydration-error")
            .is_some()
    );
    assert!(
        cat.lookup("typescript", "biome:noAmbiguousAnchorText")
            .is_some()
    );
    assert!(
        cat.lookup("typescript", "oxc:eslint/accessor-pairs")
            .is_some()
    );
    assert!(
        cat.lookup("typescript", "stylelint:color-no-invalid-hex")
            .is_some()
    );
    assert!(
        cat.lookup("typescript", "svelte:async_derived_orphan")
            .is_some()
    );
    assert!(cat.lookup("rust", "E0382").is_some());
    assert!(cat.lookup("rust", "clippy::unwrap_used").is_some());
    assert!(cat.lookup("rust", "clippy::unwrap-used").is_some());
    assert!(cat.lookup("python", "F401").is_some());
    assert!(
        cat.lookup("python", "pyright:abstractMethodInvocation")
            .is_some()
    );
    assert!(
        cat.lookup("python", "admin.E001").is_some()
            || cat.lookup("python", "caches.E001").is_some()
    );
    assert!(cat.lookup("go", "SA1000").is_some());
    assert!(cat.lookup("go", "revive:add-constant").is_some());
    assert!(cat.lookup("c_cpp", "err_undeclared_var_use").is_some());
    assert!(cat.lookup("swift", "decl_declared_here").is_some());
    assert!(cat.lookup("csharp", "ERR_NoMetadataFile").is_some());
    assert!(
        cat.lookup("dart", "ParserErrorCode.abstractStaticMethod")
            .is_some()
    );
    assert!(cat.lookup("ruby", "Bundler/DuplicatedGem").is_some());
    assert!(cat.lookup("jvm", "AlwaysThrows").is_some());
    assert!(cat.lookup("elixir", "MatchError").is_some());
    assert!(cat.lookup("global", "23505").is_some());
    assert!(cat.lookup("global", "CH_UNSUPPORTED_METHOD").is_some());
    assert!(
        cat.lookup("global", "SSL_R_CERTIFICATE_VERIFY_FAILED")
            .is_some()
    );
    assert!(cat.lookup("global", "ENOENT").is_some());
    assert!(cat.lookup("global", "EXIT_137").is_some());
    assert!(cat.lookup("global", "HTTP_429").is_some());
    assert!(cat.lookup("global", "CURLE_OPERATION_TIMEDOUT").is_some());
    assert!(
        cat.lookup("global", "GRPC_STATUS_DEADLINE_EXCEEDED")
            .is_some()
    );
    assert!(cat.lookup("global", "CrashLoopBackOff").is_some());
    assert!(cat.lookup("global", "MD001").is_some());

    let hits = cat.search("unique_violation", 10);
    assert!(hits.iter().any(|h| h.code == "23505"));
}

#[test]
fn catalog_enriches_ruff_staticcheck_and_sqlstate_diagnostics() {
    let (ruff_report, _) = run_fixture(
        "ruff.log",
        "src/app.py:12:5: F401 `os` imported but unused\n",
    );
    assert_eq!(
        ruff_report.primary_root().unwrap().code.as_deref(),
        Some("F401")
    );
    assert!(
        ruff_report
            .primary_root()
            .unwrap()
            .hint
            .as_ref()
            .is_some_and(|h| h.id == "catalog:python:F401")
    );

    let (go_report, _) = run_fixture(
        "staticcheck.log",
        "internal/re/match.go:10:2: error parsing regexp (SA1000)\n",
    );
    assert_eq!(
        go_report.primary_root().unwrap().code.as_deref(),
        Some("SA1000")
    );
    assert!(
        go_report
            .primary_root()
            .unwrap()
            .hint
            .as_ref()
            .is_some_and(|h| h.id == "catalog:go:SA1000")
    );

    let (pg_report, _) = run_fixture(
        "pg.log",
        "ERROR: duplicate key value violates unique constraint (SQLSTATE 23505)\n",
    );
    assert!(
        pg_report
            .primary_root()
            .unwrap()
            .hint
            .as_ref()
            .is_some_and(|h| h.id == "catalog:global:23505")
    );
}
