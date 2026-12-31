use crate::core::model::{Hint, Severity};
use anyhow::{Context, Result, bail};
use regex::{Regex, RegexSet};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Single embedded source of truth compiled directly into the binary.
pub const BUILTIN_RULES_TOML: &str = include_str!("../../rules/rules.toml");

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RuleSetFile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub global: GlobalRules,
    #[serde(default)]
    pub formats: Vec<FormatSpec>,
}

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct GlobalRules {
    #[serde(default)]
    pub noise_patterns: Vec<String>,
    #[serde(default)]
    pub cascade_patterns: Vec<CascadeRule>,
    #[serde(default)]
    pub hints: Vec<HintRule>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CascadeRule {
    pub pattern: String,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HintRule {
    pub id: String,
    pub category: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub pattern: Option<String>,
    pub summary: String,
    pub fix: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FormatSpec {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub envelope: bool,
    #[serde(default = "default_priority")]
    pub priority: u32,
    #[serde(default)]
    pub detect: Vec<DetectSignature>,
    #[serde(default)]
    pub noise: Vec<String>,
    #[serde(default)]
    pub cascades: Vec<CascadeRule>,
    #[serde(default)]
    pub rules: Vec<DiagnosticRule>,
    #[serde(default)]
    pub stack: Option<StackSpec>,
    #[serde(default)]
    pub causal_chain: Option<CausalChainSpec>,
    #[serde(default)]
    pub tests: Vec<TestRule>,
    #[serde(default)]
    pub repro_hints: Vec<ReproHint>,
    #[serde(default)]
    pub hints: Vec<HintRule>,
}

fn default_priority() -> u32 {
    50
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DetectSignature {
    pub pattern: String,
    #[serde(default = "default_weight")]
    pub weight: u32,
}

fn default_weight() -> u32 {
    5
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DiagnosticRule {
    pub id: String,
    pub kind: String,
    pub severity: Severity,
    #[serde(default = "default_score")]
    pub score: i32,
    #[serde(default)]
    pub is_cascade: bool,
    pub pattern: String,
    #[serde(default)]
    pub exclude_pattern: Option<String>,
    #[serde(default)]
    pub location_pattern: Option<String>,
    #[serde(default)]
    pub continuation_patterns: Vec<String>,
    #[serde(default)]
    pub note_pattern: Option<String>,
    #[serde(default)]
    pub end_pattern: Option<String>,
    #[serde(default = "default_max_continuation")]
    pub max_continuation: usize,
}

fn default_score() -> i32 {
    80
}

fn default_max_continuation() -> usize {
    8
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StackSpec {
    pub header_pattern: String,
    pub frame_pattern: String,
    #[serde(default)]
    pub fn_pattern: Option<String>,
    #[serde(default)]
    pub external_patterns: Vec<String>,
    #[serde(default)]
    pub innermost_is_root: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CausalChainSpec {
    #[serde(default)]
    pub enabled: bool,
    pub link_pattern: String,
    #[serde(default)]
    pub tail_is_root: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TestRule {
    pub pattern: String,
    #[serde(default)]
    pub repro_template: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ReproHint {
    pub pattern: String,
    pub template: String,
}

// --- Compiled runtime representations ---

#[derive(Debug)]
pub struct CompiledCascade {
    pub regex: Regex,
    pub reason: String,
}

#[derive(Debug)]
pub struct CompiledHint {
    pub id: String,
    pub category: String,
    pub code_regex: Option<Regex>,
    pub pattern: Option<Regex>,
    pub summary: String,
    pub fix: String,
}

impl CompiledHint {
    pub fn matches(&self, code: Option<&str>, haystack: &str) -> bool {
        if let Some(cr) = &self.code_regex
            && let Some(c) = code
            && cr.is_match(c)
        {
            return true;
        }
        if let Some(pr) = &self.pattern
            && pr.is_match(haystack)
        {
            return true;
        }
        false
    }

    pub fn to_hint(&self) -> Hint {
        Hint {
            id: self.id.clone(),
            category: self.category.clone(),
            summary: self.summary.clone(),
            fix: self.fix.clone(),
        }
    }
}

#[derive(Debug)]
pub struct CompiledDetect {
    pub raw: String,
    pub regex: Regex,
    pub weight: u32,
}

#[derive(Debug)]
pub struct CompiledDiagnosticRule {
    pub id: String,
    pub kind: String,
    pub severity: Severity,
    pub score: i32,
    pub is_cascade: bool,
    pub regex: Regex,
    pub exclude_regex: Option<Regex>,
    pub location_regex: Option<Regex>,
    pub continuation_regexes: Vec<Regex>,
    pub note_regex: Option<Regex>,
    pub end_regex: Option<Regex>,
    pub max_continuation: usize,
}

#[derive(Debug)]
pub struct CompiledStack {
    pub header_regex: Regex,
    pub frame_regex: Regex,
    pub fn_regex: Option<Regex>,
    pub external_regexes: Vec<Regex>,
    pub innermost_is_root: bool,
}

#[derive(Debug)]
pub struct CompiledCausalChain {
    pub enabled: bool,
    pub link_regex: Regex,
    pub tail_is_root: bool,
}

#[derive(Debug)]
pub struct CompiledTestRule {
    pub regex: Regex,
    pub repro_template: Option<String>,
}

#[derive(Debug)]
pub struct CompiledReproHint {
    pub regex: Regex,
    pub template: String,
}

#[derive(Debug)]
pub struct CompiledFormat {
    pub id: String,
    pub display_name: String,
    pub aliases: Vec<String>,
    pub envelope: bool,
    pub priority: u32,
    pub detect: Vec<CompiledDetect>,
    pub noise: Vec<Regex>,
    pub cascades: Vec<CompiledCascade>,
    pub rules: Vec<CompiledDiagnosticRule>,
    pub stack: Option<CompiledStack>,
    pub causal_chain: Option<CompiledCausalChain>,
    pub tests: Vec<CompiledTestRule>,
    pub repro_hints: Vec<CompiledReproHint>,
    pub hints: Vec<CompiledHint>,
}

impl CompiledFormat {
    pub fn matches_name(&self, name: &str) -> bool {
        let q = name.trim().to_ascii_lowercase();
        self.id.eq_ignore_ascii_case(&q) || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(&q))
    }
}

#[derive(Debug)]
pub struct CompiledRuleSet {
    pub schema_version: u32,
    pub global_noise: Vec<Regex>,
    pub global_cascades: Vec<CompiledCascade>,
    pub global_hints: Vec<CompiledHint>,
    /// Single-pass DFA matcher across all global pattern hints for O(n) scaling.
    pub global_hints_set: RegexSet,
    pub global_hints_set_map: Vec<usize>,
    pub formats: Vec<CompiledFormat>,
}

impl CompiledRuleSet {
    pub fn load_builtin() -> Result<Self> {
        let parsed: RuleSetFile =
            toml::from_str(BUILTIN_RULES_TOML).context("parsing embedded rules/rules.toml")?;
        Self::compile(parsed)
    }

    pub fn load_with_override(path: Option<&Path>, replace: bool) -> Result<Self> {
        let Some(p) = path else {
            return Self::load_builtin();
        };
        let raw = fs::read_to_string(p)
            .with_context(|| format!("reading rules file `{}`", p.display()))?;
        let user: RuleSetFile = toml::from_str(&raw)
            .with_context(|| format!("parsing rules file `{}`", p.display()))?;

        if replace {
            return Self::compile(user);
        }

        let mut base: RuleSetFile =
            toml::from_str(BUILTIN_RULES_TOML).context("parsing embedded rules/rules.toml")?;
        base.global
            .noise_patterns
            .extend(user.global.noise_patterns);
        base.global
            .cascade_patterns
            .extend(user.global.cascade_patterns);
        base.global.hints.extend(user.global.hints);

        for fmt in user.formats {
            if let Some(pos) = base.formats.iter().position(|f| f.id == fmt.id) {
                base.formats[pos] = fmt;
            } else {
                base.formats.push(fmt);
            }
        }
        Self::compile(base)
    }

    pub fn validate_file(path: &Path) -> Result<RuleSetSummary> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("reading rules file `{}`", path.display()))?;
        let parsed: RuleSetFile = toml::from_str(&raw)
            .with_context(|| format!("parsing rules file `{}`", path.display()))?;
        let compiled = Self::compile(parsed)?;
        Ok(compiled.summary())
    }

    pub fn summary(&self) -> RuleSetSummary {
        let total_rules = self.formats.iter().map(|f| f.rules.len()).sum();
        let total_hints =
            self.global_hints.len() + self.formats.iter().map(|f| f.hints.len()).sum::<usize>();
        RuleSetSummary {
            schema_version: self.schema_version,
            format_count: self.formats.len(),
            total_rules,
            total_hints,
        }
    }

    pub fn find_format(&self, id_or_alias: &str) -> Option<&CompiledFormat> {
        self.formats.iter().find(|f| f.matches_name(id_or_alias))
    }

    pub fn fallback_format(&self) -> &CompiledFormat {
        self.formats
            .iter()
            .find(|f| f.id == "generic")
            .or_else(|| self.formats.last())
            .expect("ruleset contains at least one format")
    }

    fn compile(file: RuleSetFile) -> Result<Self> {
        if file.schema_version != 1 {
            bail!(
                "unsupported rules schema_version {} (expected 1)",
                file.schema_version
            );
        }
        if file.formats.is_empty() {
            bail!("rules file must define at least one [[formats]] entry");
        }

        let mut seen_ids = HashSet::new();
        for f in &file.formats {
            if f.id.trim().is_empty() {
                bail!("format entry has empty id");
            }
            if !seen_ids.insert(f.id.clone()) {
                bail!("duplicate format id `{}` in rules file", f.id);
            }
        }

        let global_noise =
            compile_regex_list(&file.global.noise_patterns, "global.noise_patterns")?;
        let global_cascades =
            compile_cascades(&file.global.cascade_patterns, "global.cascade_patterns")?;
        let global_hints = compile_hints(&file.global.hints, "global.hints")?;
        let mut set_patterns = Vec::new();
        let mut global_hints_set_map = Vec::new();
        for (idx, h) in file.global.hints.iter().enumerate() {
            if let Some(p) = &h.pattern {
                set_patterns.push(p.as_str());
                global_hints_set_map.push(idx);
            }
        }
        let global_hints_set = RegexSet::new(&set_patterns)
            .context("compiling single-pass RegexSet for global.hints")?;

        let mut formats = Vec::with_capacity(file.formats.len());
        for f in file.formats {
            let scope = format!("format `{}`", f.id);
            let mut detect = Vec::with_capacity(f.detect.len());
            for (i, d) in f.detect.iter().enumerate() {
                detect.push(CompiledDetect {
                    raw: d.pattern.clone(),
                    regex: compile_one(&d.pattern, &format!("{scope}.detect[{i}]"))?,
                    weight: d.weight,
                });
            }
            let noise = compile_regex_list(&f.noise, &format!("{scope}.noise"))?;
            let cascades = compile_cascades(&f.cascades, &format!("{scope}.cascades"))?;
            let hints = compile_hints(&f.hints, &format!("{scope}.hints"))?;

            let mut rule_ids = HashSet::new();
            let mut rules = Vec::with_capacity(f.rules.len());
            for r in f.rules {
                if !rule_ids.insert(r.id.clone()) {
                    bail!("duplicate rule id `{}` in {scope}", r.id);
                }
                let rscope = format!("{scope}.rule `{}`", r.id);
                let regex = compile_one(&r.pattern, &format!("{rscope}.pattern"))?;
                let exclude_regex = r
                    .exclude_pattern
                    .as_deref()
                    .map(|p| compile_one(p, &format!("{rscope}.exclude_pattern")))
                    .transpose()?;
                let location_regex = r
                    .location_pattern
                    .as_deref()
                    .map(|p| compile_one(p, &format!("{rscope}.location_pattern")))
                    .transpose()?;
                let continuation_regexes = compile_regex_list(
                    &r.continuation_patterns,
                    &format!("{rscope}.continuation_patterns"),
                )?;
                let note_regex = r
                    .note_pattern
                    .as_deref()
                    .map(|p| compile_one(p, &format!("{rscope}.note_pattern")))
                    .transpose()?;
                let end_regex = r
                    .end_pattern
                    .as_deref()
                    .map(|p| compile_one(p, &format!("{rscope}.end_pattern")))
                    .transpose()?;
                rules.push(CompiledDiagnosticRule {
                    id: r.id,
                    kind: r.kind,
                    severity: r.severity,
                    score: r.score,
                    is_cascade: r.is_cascade,
                    regex,
                    exclude_regex,
                    location_regex,
                    continuation_regexes,
                    note_regex,
                    end_regex,
                    max_continuation: r.max_continuation,
                });
            }

            let stack = f
                .stack
                .map(|s| -> Result<CompiledStack> {
                    Ok(CompiledStack {
                        header_regex: compile_one(
                            &s.header_pattern,
                            &format!("{scope}.stack.header_pattern"),
                        )?,
                        frame_regex: compile_one(
                            &s.frame_pattern,
                            &format!("{scope}.stack.frame_pattern"),
                        )?,
                        fn_regex: s
                            .fn_pattern
                            .as_deref()
                            .map(|p| compile_one(p, &format!("{scope}.stack.fn_pattern")))
                            .transpose()?,
                        external_regexes: compile_regex_list(
                            &s.external_patterns,
                            &format!("{scope}.stack.external_patterns"),
                        )?,
                        innermost_is_root: s.innermost_is_root,
                    })
                })
                .transpose()?;

            let causal_chain = f
                .causal_chain
                .map(|c| -> Result<CompiledCausalChain> {
                    Ok(CompiledCausalChain {
                        enabled: c.enabled,
                        link_regex: compile_one(
                            &c.link_pattern,
                            &format!("{scope}.causal_chain.link_pattern"),
                        )?,
                        tail_is_root: c.tail_is_root,
                    })
                })
                .transpose()?;

            let mut tests = Vec::with_capacity(f.tests.len());
            for (i, t) in f.tests.into_iter().enumerate() {
                tests.push(CompiledTestRule {
                    regex: compile_one(&t.pattern, &format!("{scope}.tests[{i}]"))?,
                    repro_template: t.repro_template,
                });
            }

            let mut repro_hints = Vec::with_capacity(f.repro_hints.len());
            for (i, rh) in f.repro_hints.into_iter().enumerate() {
                repro_hints.push(CompiledReproHint {
                    regex: compile_one(&rh.pattern, &format!("{scope}.repro_hints[{i}]"))?,
                    template: rh.template,
                });
            }

            formats.push(CompiledFormat {
                id: f.id,
                display_name: f.display_name,
                aliases: f.aliases,
                envelope: f.envelope,
                priority: f.priority,
                detect,
                noise,
                cascades,
                rules,
                stack,
                causal_chain,
                tests,
                repro_hints,
                hints,
            });
        }

        Ok(Self {
            schema_version: file.schema_version,
            global_noise,
            global_cascades,
            global_hints,
            global_hints_set,
            global_hints_set_map,
            formats,
        })
    }
}

#[derive(Debug, Clone)]
pub struct RuleSetSummary {
    pub schema_version: u32,
    pub format_count: usize,
    pub total_rules: usize,
    pub total_hints: usize,
}

fn compile_one(pattern: &str, ctx: &str) -> Result<Regex> {
    if pattern.is_empty() {
        bail!("empty regex pattern in {ctx}");
    }
    Regex::new(pattern).with_context(|| format!("invalid regex in {ctx}: `{pattern}`"))
}

fn compile_regex_list(patterns: &[String], ctx: &str) -> Result<Vec<Regex>> {
    patterns
        .iter()
        .enumerate()
        .map(|(i, p)| compile_one(p, &format!("{ctx}[{i}]")))
        .collect()
}

fn compile_cascades(rules: &[CascadeRule], ctx: &str) -> Result<Vec<CompiledCascade>> {
    rules
        .iter()
        .enumerate()
        .map(|(i, r)| {
            Ok(CompiledCascade {
                regex: compile_one(&r.pattern, &format!("{ctx}[{i}]"))?,
                reason: r.reason.clone(),
            })
        })
        .collect()
}

fn compile_hints(rules: &[HintRule], ctx: &str) -> Result<Vec<CompiledHint>> {
    rules
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let hctx = format!("{ctx}[{i}] (`{}`)", r.id);
            if r.code.is_none() && r.pattern.is_none() {
                bail!("{hctx} must specify at least one of `code` or `pattern`");
            }
            let code_regex = r
                .code
                .as_deref()
                .map(|c| compile_one(&format!("^(?:{c})$"), &format!("{hctx}.code")))
                .transpose()?;
            let pattern = r
                .pattern
                .as_deref()
                .map(|p| compile_one(p, &format!("{hctx}.pattern")))
                .transpose()?;
            Ok(CompiledHint {
                id: r.id.clone(),
                category: r.category.clone(),
                code_regex,
                pattern,
                summary: r.summary.clone(),
                fix: r.fix.clone(),
            })
        })
        .collect()
}
