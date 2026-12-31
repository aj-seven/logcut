use crate::core::model::Hint;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

include!(concat!(env!("OUT_DIR"), "/catalog_gen.rs"));

/// Embedded per-language TOML file entry counts `(filename, count)`.
pub fn catalog_file_counts() -> &'static [(&'static str, usize)] {
    CATALOG_FILES
}

/// Renders TOML for a section or all sections straight from compiled `CATALOG_ENTRIES`
/// (single source in `.rodata` — avoids embedding duplicate raw TOML strings!).
pub fn render_toml_by_filter(filter: Option<&str>) -> Result<String> {
    let mut out = String::new();
    let target = filter.map(|q| q.strip_suffix(".toml").unwrap_or(q).to_ascii_lowercase());
    let mut matched = false;
    let mut cur_sec = "";
    for row in CATALOG_ENTRIES {
        if let Some(ref t) = target
            && row.section != t
            && row.category != t
            && !row.section.to_ascii_lowercase().contains(t)
        {
            continue;
        }
        matched = true;
        if row.section != cur_sec {
            if !cur_sec.is_empty() {
                out.push('\n');
            } else {
                out.push_str("# Generated from embedded logcut static catalog (single source)\nschema_version = 1\n\n");
            }
            out.push_str(&format!("[codes.{}]\n", row.section));
            cur_sec = row.section;
        }
        let code_q = serde_json::to_string(row.code)?;
        let cat_q = serde_json::to_string(row.category)?;
        let sum_q = serde_json::to_string(row.summary)?;
        match row.fix {
            Some(f) => {
                let fix_q = serde_json::to_string(f)?;
                out.push_str(&format!("{code_q} = [{cat_q}, {sum_q}, {fix_q}]\n"));
            }
            None => out.push_str(&format!("{code_q} = [{cat_q}, {sum_q}]\n")),
        }
    }
    if !matched {
        let secs: Vec<&str> = CATALOG_SECTION_COUNTS.iter().map(|(s, _)| *s).collect();
        bail!(
            "no catalog section matched `{}` (available: {})",
            filter.unwrap_or(""),
            secs.join(", ")
        );
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct CatalogMatch {
    pub section: String,
    pub code: String,
    pub category: String,
    pub summary: String,
    pub fix: Option<String>,
}

impl CatalogMatch {
    pub fn to_hint(&self) -> Hint {
        let fix = self.fix.clone().unwrap_or_else(|| {
            format!(
                "Matched upstream `{}` catalog entry `{}` (run `logcut rules lookup {}` for details).",
                self.section, self.code, self.code
            )
        });
        Hint {
            id: format!("catalog:{}:{}", self.section, self.code),
            category: self.category.clone(),
            summary: self.summary.clone(),
            fix,
        }
    }
}

#[derive(Debug, Deserialize)]
struct CatalogFile {
    schema_version: u32,
    codes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

#[derive(Debug, Default)]
pub struct Catalog {
    /// Optional runtime user overrides loaded via `--catalog` (keyed by `(section, norm_key)`).
    overrides: HashMap<(String, String), CatalogMatch>,
}

impl Catalog {
    pub fn builtin() -> Self {
        Self::default()
    }

    pub fn load_with_override(path: Option<&Path>) -> Result<Self> {
        let Some(p) = path else {
            return Ok(Self::builtin());
        };
        let raw = fs::read_to_string(p)
            .with_context(|| format!("reading catalog file `{}`", p.display()))?;
        let parsed: CatalogFile = toml::from_str(&raw)
            .with_context(|| format!("parsing catalog file `{}`", p.display()))?;
        if parsed.schema_version != 1 {
            bail!(
                "unsupported catalog schema_version {} (expected 1)",
                parsed.schema_version
            );
        }
        let mut overrides = HashMap::new();
        for (section, entries) in parsed.codes {
            for (code, fields) in entries {
                if fields.len() < 2 {
                    bail!("catalog entry `{section}.{code}` must have [category, summary(, fix)]");
                }
                let item = CatalogMatch {
                    section: section.clone(),
                    code: code.clone(),
                    category: fields[0].clone(),
                    summary: fields[1].clone(),
                    fix: fields.get(2).cloned(),
                };
                overrides.insert((section.clone(), normalize_code(&code)), item);
            }
        }
        Ok(Self { overrides })
    }

    pub fn total_entries(&self) -> usize {
        CATALOG_ENTRIES.len() + self.overrides.len()
    }

    pub fn section_counts(&self) -> Vec<(String, usize)> {
        let mut map: BTreeMap<String, usize> = CATALOG_SECTION_COUNTS
            .iter()
            .map(|&(s, c)| (s.to_string(), c))
            .collect();
        for (sec, _) in self.overrides.keys() {
            *map.entry(sec.clone()).or_default() += 1;
        }
        let mut out: Vec<(String, usize)> = map.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// O(log n) lookup by `(section, code)` with fallback to `("global", code)`.
    pub fn lookup(&self, section: &str, code: &str) -> Option<CatalogMatch> {
        let nk = normalize_code(code);
        if nk.is_empty() {
            return None;
        }
        if let Some(m) = self.lookup_exact(section, &nk) {
            return Some(m);
        }
        if section != "global"
            && let Some(m) = self.lookup_exact("global", &nk)
        {
            return Some(m);
        }
        None
    }

    /// Searches user overrides + all 11,000+ static catalog entries for exact code matches across sections.
    pub fn lookup_any(&self, code: &str) -> Vec<CatalogMatch> {
        let nk = normalize_code(code);
        let mut hits = Vec::new();
        for ((_, k), v) in &self.overrides {
            if k == &nk {
                hits.push(v.clone());
            }
        }
        for row in CATALOG_ENTRIES {
            if row.norm_key == nk {
                hits.push(row_to_match(row));
            }
        }
        hits
    }

    /// Case-insensitive substring search across codes, categories, and summaries.
    pub fn search(&self, query: &str, limit: usize) -> Vec<CatalogMatch> {
        let q = query.trim().to_ascii_lowercase();
        let mut hits = Vec::new();
        if q.is_empty() {
            return hits;
        }
        for v in self.overrides.values() {
            if matches_query(&v.code, &v.category, &v.summary, &q) {
                hits.push(v.clone());
                if limit > 0 && hits.len() >= limit {
                    return hits;
                }
            }
        }
        for row in CATALOG_ENTRIES {
            if matches_query(row.code, row.category, row.summary, &q) {
                hits.push(row_to_match(row));
                if limit > 0 && hits.len() >= limit {
                    return hits;
                }
            }
        }
        hits
    }

    fn lookup_exact(&self, section: &str, nk: &str) -> Option<CatalogMatch> {
        if let Some(m) = self.overrides.get(&(section.to_string(), nk.to_string())) {
            return Some(m.clone());
        }
        let idx = CATALOG_ENTRIES
            .binary_search_by(|r| r.section.cmp(section).then_with(|| r.norm_key.cmp(nk)))
            .ok()?;
        Some(row_to_match(&CATALOG_ENTRIES[idx]))
    }
}

pub fn normalize_code(code: &str) -> String {
    code.trim().to_ascii_lowercase().replace('-', "_")
}

fn matches_query(code: &str, category: &str, summary: &str, q: &str) -> bool {
    code.to_ascii_lowercase().contains(q)
        || category.to_ascii_lowercase().contains(q)
        || summary.to_ascii_lowercase().contains(q)
}

fn row_to_match(row: &StaticCatalogRow) -> CatalogMatch {
    CatalogMatch {
        section: row.section.to_string(),
        code: row.code.to_string(),
        category: row.category.to_string(),
        summary: row.summary.to_string(),
        fix: row.fix.map(str::to_string),
    }
}
