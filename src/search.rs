//! Core search for byeoljari: tokenize, weight, score, rank.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::opencode_config::ConfigWarning;

pub fn default_roots_with_warnings() -> (Vec<PathBuf>, Vec<ConfigWarning>) {
    if let Ok(v) = std::env::var("BYEOLJARI_SKILLS") {
        let roots: Vec<PathBuf> = std::env::split_paths(&v)
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        if !roots.is_empty() {
            return (roots, Vec::new());
        }
    }

    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let home = Path::new(&home);
    let mut roots = Vec::new();
    let mut push = |path: PathBuf| {
        if path.is_dir() && !roots.contains(&path) {
            roots.push(path);
        }
    };

    // OpenCode precedence, low to high: Claude compatibility, agents
    // compatibility, then OpenCode's own global and project sources.
    push(home.join(".claude").join("skills"));
    for ancestor in project_ancestors() {
        push(ancestor.join(".claude").join("skills"));
    }
    push(home.join(".agents").join("skills"));
    for ancestor in project_ancestors() {
        push(ancestor.join(".agents").join("skills"));
    }
    push(home.join(".config").join("opencode").join("skills"));
    for ancestor in project_ancestors() {
        push(ancestor.join(".opencode").join("skills"));
    }
    let mut warnings = Vec::new();
    crate::opencode_config::append_roots_with(
        &mut roots,
        home,
        &project_ancestors(),
        &mut |w| warnings.push(w),
    );
    (roots, warnings)
}

pub fn default_roots() -> Vec<PathBuf> {
    let (roots, warnings) = default_roots_with_warnings();
    for warning in warnings {
        eprintln!("{warning}");
    }
    roots
}

fn project_ancestors() -> Vec<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut dirs = Vec::new();
    let mut current = Some(cwd.as_path());
    while let Some(dir) = current {
        dirs.push(dir.to_path_buf());
        current = dir.parent();
    }
    dirs.reverse();
    dirs
}

/// Korean/English bridge: map query words to likely English skill vocabulary.
/// The weight matters: intent words (버그, 디버깅) steer harder than domain words.
const STOP: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "with", "is", "are", "be",
    "it", "this", "that", "my", "me", "i", "you", "we", "they", "use", "using", "좀", "이",
    "그", "저", "것",
    "수", "등", "및", "그리고", "하지만", "하는", "하게", "해서", "으로", "에서", "에게", "부터",
    "까지", "해줘", "해주세요", "알려줘", "보여줘", "만들어줘", "찾아줘", "도와줘", "어때", "어떤",
    "어떻게",
];

fn char_len(s: &str) -> usize {
    s.chars().count()
}

fn is_hangul(c: char) -> bool {
    // Precomposed syllables, decomposed Jamo, compatibility Jamo, and the
    // halfwidth forms. NFD text from macOS files arrives as decomposed Jamo.
    matches!(
        c,
        '\u{AC00}'..='\u{D7A3}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{D7B0}'..='\u{D7FF}'
            | '\u{FFA0}'..='\u{FFDC}'
    )
}

/// True when the text contains any Hangul character.
pub fn contains_hangul(s: &str) -> bool {
    s.chars().any(is_hangul)
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

fn push_stem(out: &mut HashSet<String>, s: String) {
    if char_len(&s) >= 3 && s.chars().any(is_vowel) {
        out.insert(s);
    }
}

fn add_stem_variants(base: &str, out: &mut HashSet<String>) {
    let chars: Vec<char> = base.chars().collect();
    let mut doubled = false;
    if chars.len() >= 4 {
        let last = chars[chars.len() - 1];
        let prev = chars[chars.len() - 2];
        // running -> runn -> run, planning -> plann -> plan, debugging -> debugg -> debug
        if last == prev && last.is_ascii_alphabetic() && !matches!(last, 'l' | 's' | 'z') {
            let mut trimmed = base.to_string();
            trimmed.pop();
            push_stem(out, trimmed);
            doubled = true;
        }
    }
    push_stem(out, base.to_string());
    // parsing -> pars -> parse, using -> us -> use
    if !doubled && !base.ends_with('e') && base.chars().any(is_vowel) {
        push_stem(out, format!("{base}e"));
    }
}

fn add_english_variants(w: &str, out: &mut HashSet<String>) {
    let n = w.len();
    if n > 4 && w.ends_with("ies") {
        push_stem(out, format!("{}y", &w[..n - 3]));
    }
    if n > 4 && w.ends_with("ing") {
        add_stem_variants(&w[..n - 3], out);
    }
    if n > 3 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("ies") {
        push_stem(out, w[..n - 1].to_string());
        if n > 4
            && (w.ends_with("ses")
                || w.ends_with("xes")
                || w.ends_with("zes")
                || w.ends_with("ches")
                || w.ends_with("shes"))
        {
            push_stem(out, w[..n - 2].to_string());
        }
    }
    if n > 5 && w.ends_with("ed") {
        add_stem_variants(&w[..n - 2], out);
    }
    if w.chars().any(|c| c.is_ascii_digit()) {
        let mut part = String::new();
        let mut prev_digit: Option<bool> = None;
        for c in w.chars() {
            let is_digit = c.is_ascii_digit();
            if let Some(prev) = prev_digit
                && prev != is_digit
                && !part.is_empty()
            {
                if char_len(&part) > 1 {
                    out.insert(std::mem::take(&mut part));
                } else {
                    part.clear();
                }
            }
            part.push(c);
            prev_digit = Some(is_digit);
        }
        if char_len(&part) > 1 {
            out.insert(part);
        }
    }
}

fn normalized_words(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut normalized = String::with_capacity(lower.len() + 8);
    for c in lower.chars() {
        if c.is_alphanumeric() {
            normalized.push(c);
        } else if !normalized.ends_with(' ') {
            normalized.push(' ');
        }
    }
    normalized
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

pub fn tokenize(text: &str) -> Vec<String> {
    let mut out: HashSet<String> = HashSet::new();
    for raw in normalized_words(text) {
        if char_len(&raw) < 2 || STOP.contains(&raw.as_str()) {
            continue;
        }
        if char_len(&raw) < 2 || STOP.contains(&raw.as_str()) {
            continue;
        }
        out.insert(raw.clone());
        add_english_variants(&raw, &mut out);
    }
    out.into_iter().collect()
}

/// Total weight budget for synonym-expanded tokens per query unit.
const SYNONYM_WEIGHT_BUDGET: f64 = 0.55;
const MAX_SYNONYM_GROUP_MEMBERS: usize = 4;
const MAX_SYNONYM_TERM_WORDS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SynonymRelation {
    Equivalent,
    Related,
    Variant,
}

impl SynonymRelation {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "equivalent" => Some(Self::Equivalent),
            "related" => Some(Self::Related),
            "variant" => Some(Self::Variant),
            _ => None,
        }
    }

    fn active(self) -> bool {
        matches!(self, Self::Equivalent | Self::Variant)
    }
}

#[derive(Debug, Clone)]
struct SynonymTerm {
    words: Vec<String>,
    tokens: Vec<String>,
}

#[derive(Debug, Clone)]
struct SynonymGroup {
    relation: SynonymRelation,
    members: Vec<SynonymTerm>,
}

fn parse_synonyms(text: &str) -> Vec<SynonymGroup> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(raw_groups) = root.get("groups").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    for raw in raw_groups {
        let Some(relation) = raw
            .get("relation")
            .and_then(|v| v.as_str())
            .and_then(SynonymRelation::parse)
        else {
            continue;
        };
        let Some(raw_members) = raw.get("members").and_then(|v| v.as_array()) else {
            continue;
        };
        if !(2..=MAX_SYNONYM_GROUP_MEMBERS).contains(&raw_members.len()) {
            continue;
        }
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        let mut valid = true;
        for raw_member in raw_members {
            let Some(member) = raw_member.as_str() else {
                valid = false;
                break;
            };
            let words: Vec<String> = normalized_words(member)
                .into_iter()
                .filter(|w| char_len(w) >= 2 && !STOP.contains(&w.as_str()))
                .collect();
            if words.is_empty() || words.len() > MAX_SYNONYM_TERM_WORDS {
                valid = false;
                break;
            }
            let mut tokens = tokenize(member);
            tokens.sort();
            if tokens.is_empty() {
                valid = false;
                break;
            }
            let key = words.join(" ");
            if !seen.insert(key) {
                valid = false;
                break;
            }
            members.push(SynonymTerm { words, tokens });
        }
        if valid {
            groups.push(SynonymGroup { relation, members });
        }
    }
    groups
}

fn synonyms() -> &'static [SynonymGroup] {
    static CELL: OnceLock<Vec<SynonymGroup>> = OnceLock::new();
    CELL.get_or_init(|| parse_synonyms(include_str!("../aliases/synonyms.json")))
}

const CAPABILITY_LABELS: &[(&str, &str)] = &[
    ("debugging", "debugging bug error crash"),
    ("security", "security audit vulnerability"),
    ("accessibility", "accessibility a11y"),
    ("design", "design ui"),
    ("animation", "animation motion"),
    ("documents", "docs documentation document"),
    ("research", "research literature"),
    ("marketing", "marketing growth"),
    ("science", "science scientific"),
    ("browser", "browser automation"),
    ("planning", "planning plan"),
    ("refactor", "refactor simplify"),
    ("review", "review"),
    ("performance", "performance optimization"),
    ("data", "data analysis"),
    ("architecture", "architecture codebase"),
    ("skill", "skill skills"),
];

fn split_label(text: &str) -> Option<(&str, &str)> {
    let (head, rest) = text.split_once(':')?;
    let head = head.trim().to_lowercase();
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    CAPABILITY_LABELS
        .iter()
        .find(|(label, _)| *label == head)
        .map(|(label, _)| (*label, rest))
}

#[derive(Debug, Clone)]
struct QueryUnit {
    word: String,
    tokens: Vec<(String, f64)>,
}

#[derive(Debug, Clone)]
struct QueryPlan {
    weights: HashMap<String, f64>,
    units: Vec<QueryUnit>,
}

fn insert_token(tokens: &mut Vec<(String, f64)>, token: String, weight: f64) {
    if let Some(existing) = tokens.iter_mut().find(|(t, _)| *t == token) {
        if weight > existing.1 {
            existing.1 = weight;
        }
    } else {
        tokens.push((token, weight));
    }
}

/// Words that appear in marketing copy and rarely carry task intent.
pub(crate) const GENERIC_TERMS: &[&str] = &[
    "best",
    "practice",
    "practices",
    "guide",
    "guides",
    "tips",
    "advanced",
    "complete",
    "ultimate",
    "modern",
    "simple",
    "quick",
    "effective",
    "pro",
    "expert",
    "awesome",
    "great",
];

/// Abbreviations that expand to the words a skill description actually uses.
/// English keys only: the engine no longer translates other languages.
const ABBREVIATIONS: &[(&str, &str)] = &[
    ("api", "api endpoint rest graphql"),
    ("ppt", "pptx slides presentation deck"),
    ("pptx", "pptx slides presentation deck"),
    ("pdf", "pdf document"),
    ("excel", "xlsx spreadsheet"),
    ("xls", "xlsx spreadsheet"),
    ("word", "docx document"),
    ("doc", "docx document"),
    ("tdd", "tdd test-driven testing test"),
    ("ui", "ui design interface"),
    ("ux", "ux design usability"),
    ("seo", "seo search optimization"),
    ("mcp", "mcp server protocol"),
];

#[derive(Debug, Clone)]
struct SynonymCandidate {
    start: usize,
    end: usize,
    group: usize,
    member: usize,
    term: String,
}

/// Expand query units with equivalent/variant synonyms from `lexicon`.
///
/// Matching uses snapshots of the units so newly added tokens/words never
/// trigger another hop. Each unit splits `SYNONYM_WEIGHT_BUDGET` evenly over
/// its newly added tokens.
fn apply_synonym_expansions(units: &mut [QueryUnit], lexicon: &[SynonymGroup]) {
    let base_words: Vec<String> = units.iter().map(|u| u.word.clone()).collect();
    let base_tokens: Vec<Vec<String>> = units
        .iter()
        .map(|u| u.tokens.iter().map(|(t, _)| t.clone()).collect())
        .collect();

    let mut candidates = Vec::new();
    for (g_idx, group) in lexicon.iter().enumerate() {
        if !group.relation.active() {
            continue;
        }
        for (m_idx, member) in group.members.iter().enumerate() {
            if member.words.is_empty() {
                continue;
            }
            let term = member.words.join(" ");
            if member.words.len() == 1 {
                let word = &member.words[0];
                for (i, tokens) in base_tokens.iter().enumerate() {
                    if tokens.iter().any(|t| t == word) {
                        candidates.push(SynonymCandidate {
                            start: i,
                            end: i + 1,
                            group: g_idx,
                            member: m_idx,
                            term: term.clone(),
                        });
                    }
                }
            } else {
                let len = member.words.len();
                if base_words.len() >= len {
                    for start in 0..=base_words.len() - len {
                        if base_words[start..start + len] == member.words[..] {
                            candidates.push(SynonymCandidate {
                                start,
                                end: start + len,
                                group: g_idx,
                                member: m_idx,
                                term: term.clone(),
                            });
                        }
                    }
                }
            }
        }
    }

    // Longest spans win; ties are broken by position and term text so the
    // outcome does not depend on lexicon group order.
    candidates.sort_by(|a, b| {
        let a_len = a.end - a.start;
        let b_len = b.end - b.start;
        b_len
            .cmp(&a_len)
            .then_with(|| a.start.cmp(&b.start))
            .then_with(|| a.term.cmp(&b.term))
            .then_with(|| a.group.cmp(&b.group))
            .then_with(|| a.member.cmp(&b.member))
    });

    let mut selected_spans: Vec<(usize, usize)> = Vec::new();
    let mut selected: Vec<&SynonymCandidate> = Vec::new();
    for cand in &candidates {
        let span = (cand.start, cand.end);
        if selected_spans.contains(&span) {
            // Same span: union all matching candidates.
            selected.push(cand);
            continue;
        }
        if selected_spans
            .iter()
            .any(|&(s, e)| cand.start < e && s < cand.end)
        {
            continue;
        }
        selected_spans.push(span);
        selected.push(cand);
    }

    let mut unit_candidates: Vec<HashSet<String>> = vec![HashSet::new(); units.len()];
    for cand in selected {
        let group = &lexicon[cand.group];
        for (idx, member) in group.members.iter().enumerate() {
            if idx == cand.member {
                continue;
            }
            for token in &member.tokens {
                for slot in unit_candidates.iter_mut().take(cand.end).skip(cand.start) {
                    slot.insert(token.clone());
                }
            }
        }
    }

    for (i, unit) in units.iter_mut().enumerate() {
        let base: HashSet<&str> = base_tokens[i].iter().map(|s| s.as_str()).collect();
        let mut tokens: Vec<String> = unit_candidates[i]
            .iter()
            .filter(|t| !base.contains(t.as_str()))
            .cloned()
            .collect();
        tokens.sort();
        if tokens.is_empty() {
            continue;
        }
        let weight = SYNONYM_WEIGHT_BUDGET / tokens.len() as f64;
        for token in tokens {
            insert_token(&mut unit.tokens, token, weight);
        }
    }
}

fn build_query(text: &str) -> QueryPlan {
    let (label, body) = match split_label(text) {
        Some((label, body)) => (Some(label), body),
        None => (None, text),
    };

    // One unit per query word. Inflections and stems are alternatives for
    // matching and coverage.
    let mut units = Vec::new();
    for w in normalized_words(body) {
        if w.is_empty() || STOP.contains(&w.as_str()) || char_len(&w) < 2 {
            continue;
        }
        let mut tokens: Vec<(String, f64)> = Vec::new();
        insert_token(&mut tokens, w.clone(), 1.0);
        let mut variants = HashSet::new();
        add_english_variants(&w, &mut variants);
        for t in variants {
            insert_token(&mut tokens, t, 1.0);
        }
        units.push(QueryUnit {
            word: w,
            tokens,
        });
    }

    for (abbr, expansion) in ABBREVIATIONS {
        let expansions = tokenize(expansion);
        for unit in &mut units {
            if unit.tokens.iter().any(|(t, _)| t == abbr) {
                for t in &expansions {
                    insert_token(&mut unit.tokens, t.clone(), 1.0);
                }
            }
        }
    }

    apply_synonym_expansions(&mut units, synonyms());

    let mut weights: HashMap<String, f64> = HashMap::new();
    // The capability label is a soft prior: it steers, but a specific keyword
    // in the task must be able to outrank it. It is not a coverage unit.
    if let Some(label) = label {
        let expansion = CAPABILITY_LABELS
            .iter()
            .find(|(l, _)| *l == label)
            .map(|(_, e)| *e)
            .unwrap_or(label);
        for t in tokenize(expansion) {
            weights.entry(t).or_insert(0.6);
        }
    }
    for unit in &units {
        // Generic words still count for coverage, but they must not score:
        // "best practices" in a skill name should not beat task vocabulary.
        if GENERIC_TERMS.contains(&unit.word.as_str()) {
            continue;
        }
        for (t, weight) in &unit.tokens {
            weights
                .entry(t.clone())
                .and_modify(|w| {
                    if *weight > *w {
                        *w = *weight;
                    }
                })
                .or_insert(*weight);
        }
    }

    QueryPlan { weights, units }
}

#[derive(Debug, Clone)]
pub struct SkillFile {
    pub id: String,
    pub file: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub hidden: bool,
    pub file: PathBuf,
    id_tokens: HashSet<String>,
    name_tokens: HashSet<String>,
    alias_tokens: HashSet<String>,
    desc_tokens: HashSet<String>,
    desc_lower: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum MatchField {
    Id,
    Name,
    Alias,
    Description,
    None,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Hit {
    pub id: String,
    pub name: String,
    pub description: String,
    pub hidden: bool,
    pub score: f64,
    pub matched: Vec<String>,
    pub coverage: f64,
    pub best_field: MatchField,
}

/// Byte range of the frontmatter body, excluding the `---` delimiters.
/// A closing delimiter is a line that is exactly `---` (trailing whitespace
/// allowed); indented or prefixed dash lines are content.
pub fn frontmatter_range(text: &str) -> Option<(usize, usize)> {
    let start = if text.starts_with("---\n") {
        4
    } else if text.starts_with("---\r\n") {
        5
    } else {
        return None;
    };
    let mut offset = start;
    for line in text[start..].split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n', ' ', '\t']);
        if trimmed == "---" {
            return Some((start, offset));
        }
        offset += line.len();
    }
    None
}

fn parse_frontmatter(text: &str) -> Option<&str> {
    let (start, end) = frontmatter_range(text)?;
    Some(&text[start..end])
}

/// The skill body after the closing `---` line.
pub fn frontmatter_body(text: &str) -> Option<&str> {
    let (_, end) = frontmatter_range(text)?;
    let rest = &text[end..];
    let line_end = rest.find('\n').map(|i| i + 1).unwrap_or(rest.len());
    Some(&rest[line_end..])
}

fn field(fm: &str, key: &str) -> Option<String> {
    let lines: Vec<&str> = fm.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        let Some(value) = rest.strip_prefix(':') else {
            continue;
        };
        let v = value.trim();
        // YAML block scalars: `description: >-` followed by indented lines.
        if matches!(v, ">" | ">-" | "|" | "|-") {
            let mut parts = Vec::new();
            for next in &lines[i + 1..] {
                if next.trim().is_empty() {
                    continue;
                }
                if next.starts_with(' ') || next.starts_with('\t') {
                    parts.push(next.trim());
                } else {
                    break;
                }
            }
            return Some(parts.join(" "));
        }
        // Plain scalars may continue on indented lines.
        let mut parts = Vec::new();
        let first = v.trim_matches(|c| c == '"' || c == '\'');
        if !first.is_empty() {
            parts.push(first.to_string());
        }
        for next in &lines[i + 1..] {
            if next.trim().is_empty() {
                continue;
            }
            if next.starts_with(' ') || next.starts_with('\t') {
                parts.push(next.trim().to_string());
            } else {
                break;
            }
        }
        return Some(parts.join(" "));
    }
    None
}

pub fn is_hidden(fm: &str) -> bool {
    for line in fm.lines() {
        if let Some(rest) = line.strip_prefix("disable-model-invocation:")
            && rest.split_whitespace().next() == Some("true")
        {
            return true;
        }
        if line.trim() == "opencode/autoinvoke: false" {
            return true;
        }
    }
    false
}

fn aliases_path() -> PathBuf {
    if let Ok(p) = std::env::var("BYEOLJARI_ALIASES")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    Path::new(&home)
        .join(".config")
        .join("byeoljari")
        .join("aliases.json")
}

const DEFAULT_ALIASES: &str = include_str!("../aliases/default.json");

fn load_aliases() -> HashMap<String, Vec<String>> {
    if std::env::var("BYEOLJARI_NO_ALIASES").is_ok() {
        return HashMap::new();
    }
    let mut map: HashMap<String, Vec<String>> =
        serde_json::from_str(DEFAULT_ALIASES).unwrap_or_default();
    // A user file adds to the bundled defaults.
    if let Ok(text) = fs::read_to_string(aliases_path())
        && let Ok(user) = serde_json::from_str::<HashMap<String, Vec<String>>>(&text)
    {
        for (id, list) in user {
            map.entry(id).or_default().extend(list);
        }
    }
    map
}

/// One skill definition on disk. Duplicate ids across roots are possible.
pub fn discover_skill_files(root: &Path) -> Vec<SkillFile> {
    let mut out = Vec::new();
    walk_skill_dir(root, 0, &mut out);
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// Count `SKILL.md` files under a directory, including plugin caches that
/// normal discovery skips (it does not descend into `node_modules`).
/// `status` uses this to describe sources it does not manage.
pub fn count_skill_files(root: &Path) -> usize {
    fn walk(dir: &Path, out: &mut usize) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                walk(&path, out);
            } else if path.file_name().and_then(|n| n.to_str()) == Some("SKILL.md") {
                *out += 1;
            }
        }
    }
    let mut count = 0;
    walk(root, &mut count);
    count
}

fn walk_skill_dir(dir: &Path, depth: usize, out: &mut Vec<SkillFile>) {
    // OpenCode searches six directories below the source root.
    if depth >= 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        // Do not follow symlinks: hiding a skill must never edit its target.
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            // OpenCode treats root-level markdown files as flat skills.
            if depth == 0
                && path.extension().and_then(|e| e.to_str()) == Some("md")
                && name != "SKILL.md"
                && let Some(id) = path.file_stem().and_then(|s| s.to_str())
            {
                out.push(SkillFile {
                    id: id.to_string(),
                    file: path,
                });
            }
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        if skill_md.is_file() {
            out.push(SkillFile {
                id: name,
                file: skill_md,
            });
            continue;
        }
        walk_skill_dir(&path, depth + 1, out);
    }
}

pub fn load_skills(roots: &[PathBuf]) -> Vec<Skill> {
    let mut by_id: HashMap<String, Skill> = HashMap::new();
    // Later roots win, matching OpenCode precedence.
    for root in roots {
        for sf in discover_skill_files(root) {
            let Ok(text) = fs::read_to_string(&sf.file) else {
                continue;
            };
            let fm = parse_frontmatter(&text).unwrap_or("");
            let name = field(fm, "name").unwrap_or_else(|| sf.id.clone());
            let description = field(fm, "description").unwrap_or_default();
            let skill = Skill {
                id_tokens: tokenize(&sf.id.replace(['-', '_'], " ")).into_iter().collect(),
                name_tokens: tokenize(&name).into_iter().collect(),
                alias_tokens: HashSet::new(),
                desc_tokens: tokenize(&description).into_iter().collect(),
                desc_lower: description.to_lowercase(),
                hidden: is_hidden(fm),
                id: sf.id,
                name,
                description,
                file: sf.file,
            };
            by_id.insert(skill.id.clone(), skill);
        }
    }

    let mut rows: Vec<Skill> = by_id.into_values().collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let aliases = load_aliases();
    if !aliases.is_empty() {
        for s in &mut rows {
            let Some(list) = aliases.get(&s.id) else { continue };
            let mut tokens = HashSet::new();
            for alias in list {
                for t in tokenize(alias) {
                    tokens.insert(t);
                }
            }
            s.alias_tokens = tokens;
        }
    }
    rows
}

#[derive(Debug, Clone)]
pub struct LoadedSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub hidden: bool,
    pub base: PathBuf,
    pub files: Vec<String>,
    pub body: String,
}

pub fn load_skill(id: &str, roots: &[PathBuf]) -> Result<LoadedSkill, String> {
    let skill = load_skills(roots)
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("unknown skill id \"{id}\""))?;
    let text =
        fs::read_to_string(&skill.file).map_err(|e| format!("{}: {e}", skill.file.display()))?;
    let body = frontmatter_body(&text)
        .unwrap_or(&text)
        .trim_start()
        .to_string();
    let base = skill
        .file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let files = if skill.file.file_name().and_then(|n| n.to_str()) == Some("SKILL.md") {
        supporting_files(&base)
    } else {
        Vec::new()
    };
    Ok(LoadedSkill {
        id: skill.id,
        name: skill.name,
        description: skill.description,
        hidden: skill.hidden,
        base,
        files,
        body,
    })
}

fn supporting_files(base: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
        if depth > 4 || out.len() >= 20 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if out.len() >= 20 {
                return;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_file() {
                if path.file_name().and_then(|n| n.to_str()) == Some("SKILL.md") {
                    continue;
                }
                if let Ok(rel) = path.strip_prefix(base) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            } else if meta.is_dir() {
                walk(base, &path, depth + 1, out);
            }
        }
    }

    let mut out = Vec::new();
    walk(base, base, 0, &mut out);
    out
}

fn normalized_phrase(q: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in q.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
            space = false;
        } else if !space && !out.is_empty() {
            out.push(' ');
            space = true;
        }
    }
    out.trim().to_string()
}

fn translation_suffix(id: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "-ar", "-de", "-es", "-zh", "-zht", "-ja", "-fr", "-pt", "-ru", "-ko", "-it", "-nl",
        "-pl", "-tr", "-vi", "-th", "-id",
    ];
    SUFFIXES.iter().any(|s| id.ends_with(s))
}

fn skill_contains(s: &Skill, t: &str) -> bool {
    s.id_tokens.contains(t)
        || s.name_tokens.contains(t)
        || s.alias_tokens.contains(t)
        || s.desc_tokens.contains(t)
}

/// Minimum share of query words that must match a skill.
pub(crate) const MIN_COVERAGE: f64 = 0.5;
/// Below this score the match is too weak to trust at 380+ skills.
pub(crate) const MIN_TOP_SCORE: f64 = 3.0;
/// Top1 must beat top2 by this relative margin when both exist.
pub(crate) const MIN_SCORE_GAP: f64 = 0.05;

/// Number of distinct query words after stopword removal.
pub fn query_unit_count(query: &str) -> usize {
    build_query(query).units.len()
}

/// Reject queries that are not English keywords.
///
/// The catalog and its labels are English, so a Korean prompt can only produce
/// a bad match. Failing loudly lets the caller translate and retry.
pub fn ensure_english(query: &str) -> Result<(), String> {
    if query.trim().is_empty() {
        return Err("missing query".to_string());
    }
    if query.chars().any(is_hangul) {
        return Err("English keywords only — translate the task first.".to_string());
    }
    Ok(())
}

/// Returns query units that no skill in `rows` contains in any field.
/// Order follows the query; duplicates removed.
pub fn missing_units(query: &str, rows: &[Skill]) -> Vec<String> {
    let plan = build_query(query);
    let mut out: Vec<String> = Vec::new();
    for unit in &plan.units {
        let covered = unit
            .tokens
            .iter()
            .any(|(t, _)| rows.iter().any(|s| skill_contains(s, t)));
        if !covered && !out.contains(&unit.word) {
            out.push(unit.word.clone());
        }
    }
    out
}

pub fn bm25_rank(query: &str, rows: &[Skill]) -> Vec<Hit> {
    let QueryPlan { weights, units } = build_query(query);
    if weights.is_empty() {
        return Vec::new();
    }
    let q: Vec<String> = weights.keys().cloned().collect();

    let mut df: HashMap<String, usize> = HashMap::new();
    for t in &q {
        df.insert(t.clone(), rows.iter().filter(|s| skill_contains(s, t)).count());
    }
    let total = rows.len() as f64;
    let idf = |t: &str| (1.0 + total / (*df.get(t).unwrap_or(&0)).max(1) as f64).ln();
    let body = split_label(query).map(|(_, body)| body).unwrap_or(query);
    let phrase = normalized_phrase(body);

    let mut hits = Vec::new();
    for s in rows {
        let mut id_score = 0.0;
        let mut name_score = 0.0;
        let mut alias_score = 0.0;
        let mut desc_score = 0.0;
        let mut matched: Vec<String> = Vec::new();
        let mut best_slot: Option<i32> = None;

        for t in &q {
            let w = idf(t) * weights[t];
            let hit = if s.id_tokens.contains(t) {
                Some((if char_len(&s.id) <= 3 { 1.8 } else { 3.0 }, 0))
            } else if s.name_tokens.contains(t) {
                Some((2.6, 1))
            } else if s.alias_tokens.contains(t) {
                Some((2.2, 2))
            } else if s.desc_tokens.contains(t) {
                Some((1.0, 3))
            } else {
                None
            };
            if let Some((hit, slot)) = hit {
                best_slot = Some(best_slot.map_or(slot, |s| s.min(slot)));
                match slot {
                    0 => id_score += w * hit,
                    1 => name_score += w * hit,
                    2 => alias_score += w * hit,
                    _ => desc_score += w * hit,
                }
                if !matched.contains(t) {
                    matched.push(t.clone());
                }
            }
        }

        let length_norm = 1.0 / (1.0 + s.desc_tokens.len() as f64 / 30.0).sqrt();
        let mut score = id_score + name_score + alias_score + desc_score * length_norm;
        if phrase.len() >= 5 && s.desc_lower.contains(&phrase) {
            score += 3.5;
        }
        if phrase.len() >= 5 && s.id.replace(['-', '_'], " ").contains(&phrase) {
            score += 4.0;
        }
        if matched.len() >= 2 {
            score += 0.6 * (matched.len() - 1) as f64;
        }
        let unit_hits = units
            .iter()
            .filter(|unit| unit.tokens.iter().any(|(t, _)| skill_contains(s, t)))
            .count();
        let coverage = if units.is_empty() {
            1.0
        } else {
            (unit_hits as f64 / units.len() as f64).min(1.0)
        };
        score *= 0.55 + 0.45 * coverage;
        let best_field = match best_slot {
            Some(0) => MatchField::Id,
            Some(1) => MatchField::Name,
            Some(2) => MatchField::Alias,
            Some(3) => MatchField::Description,
            _ => MatchField::None,
        };
        const FORMATS: &[&str] = &["xlsx", "docx", "pptx", "xls", "doc", "ppt", "pdf"];
        if q.iter().any(|t| t.as_str() == s.id) && FORMATS.contains(&s.id.as_str()) {
            score += 12.0;
        }
        if translation_suffix(&s.id) {
            score *= 0.25;
        }
        if score > 0.0 {
            hits.push(Hit {
                id: s.id.clone(),
                name: s.name.clone(),
                description: s.description.clone(),
                hidden: s.hidden,
                score,
                matched: matched.clone(),
                coverage,
                best_field,
            });
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });
    hits
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn search(query: &str, limit: usize, roots: &[PathBuf]) -> (Vec<Skill>, Vec<Hit>) {
    let rows = load_skills(roots);
    let mut hits = bm25_rank(query, &rows);
    hits.truncate(limit);
    (rows, hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routing_rows() -> Vec<Skill> {
        vec![
            skill_row(
                "diagnosing-bugs",
                "diagnosing bugs",
                "Debug failing tests and diagnose the root cause of bugs and crashes.",
            ),
            skill_row(
                "xlsx",
                "xlsx",
                "Create and edit Excel spreadsheets, extract tables, and work with workbooks.",
            ),
            skill_row(
                "docx",
                "docx",
                "Create and edit Word documents and reports.",
            ),
        ]
    }

    fn top(q: &str) -> Option<String> {
        bm25_rank(q, &routing_rows()).first().map(|h| h.id.clone())
    }

    #[test]
    fn english_plurals() {
        let t = tokenize("vulnerabilities reviews");
        assert!(t.contains(&"vulnerability".to_string()));
        assert!(t.contains(&"review".to_string()));
    }

    #[test]
    fn capability_label_is_a_soft_prior() {
        let w = build_query("marketing: ads not converting").weights;
        assert_eq!(w.get("ads"), Some(&1.0));
        assert!(w.get("marketing").copied().unwrap_or(0.0) < 1.0);
    }

    #[test]
    fn mixed_alphanumeric_tokens_split() {
        let t = tokenize("last30days");
        assert!(t.contains(&"last".to_string()));
        assert!(t.contains(&"30".to_string()));
        assert!(t.contains(&"days".to_string()));
    }

    #[test]
    fn reads_yaml_block_scalar_descriptions() {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("byeoljari-block-{n}"));
        std::fs::create_dir_all(dir.join("x")).unwrap();
        std::fs::write(
            dir.join("x").join("SKILL.md"),
            "---\nname: x\ndescription: >-\n  line one\n  line two\n---\n",
        )
        .unwrap();
        let rows = load_skills(&[dir.clone()]);
        assert_eq!(rows[0].description, "line one line two");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn count_skill_files_walks_plugin_caches() {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("byeoljari-count-{n}"));
        std::fs::create_dir_all(dir.join("a/node_modules/pkg/skills/x")).unwrap();
        std::fs::write(
            dir.join("a/node_modules/pkg/skills/x/SKILL.md"),
            "---\nname: x\ndescription: x\n---\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: top\ndescription: top\n---\n",
        )
        .unwrap();
        assert_eq!(count_skill_files(&dir), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn synonyms_weigh_less_than_direct_terms() {
        let w = build_query("결제 실패").weights;
        assert_eq!(w.get("결제"), Some(&1.0));
        assert!(w.get("payment").copied().unwrap_or(0.0) < 1.0);
    }

    #[test]
    fn hit_exposes_coverage_and_best_field() {
        let rows = vec![fixture("security-audit", "security audit vulnerability")];
        let hits = bm25_rank("security audit", &rows);
        let hit = hits.first().unwrap();
        assert!(hit.coverage > 0.9);
        assert_eq!(hit.best_field, MatchField::Id);
    }

    #[test]
    fn description_only_hit_reports_description_field() {
        let rows = vec![fixture("misc", "security audit vulnerability")];
        let hits = bm25_rank("security", &rows);
        let hit = hits.first().unwrap();
        assert_eq!(hit.best_field, MatchField::Description);
    }

    #[test]
    fn routes_debugging() {
        assert_eq!(top("debug bug root cause").as_deref(), Some("diagnosing-bugs"));
    }

    #[test]
    fn routes_xlsx() {
        assert_eq!(
            top("excel spreadsheet extract table").as_deref(),
            Some("xlsx")
        );
    }

    #[test]
    fn routes_docx() {
        assert_eq!(top("word document report").as_deref(), Some("docx"));
    }

    #[test]
    fn nonsense_has_no_match() {
        assert!(bm25_rank("zxqv wplk", &routing_rows()).is_empty());
    }

    fn fixture(id: &str, desc: &str) -> Skill {
        Skill {
            id: id.to_string(),
            name: id.to_string(),
            description: desc.to_string(),
            hidden: false,
            file: PathBuf::new(),
            id_tokens: tokenize(&id.replace(['-', '_'], " ")).into_iter().collect(),
            name_tokens: tokenize(id).into_iter().collect(),
            alias_tokens: HashSet::new(),
            desc_tokens: tokenize(desc).into_iter().collect(),
            desc_lower: desc.to_lowercase(),
        }
    }

    fn score_of(query: &str, id: &str, desc: &str) -> f64 {
        let rows = vec![fixture(id, desc)];
        bm25_rank(query, &rows)
            .into_iter()
            .find(|h| h.id == id)
            .map(|h| h.score)
            .unwrap_or(0.0)
    }

    #[test]
    fn label_does_not_pollute_phrase_bonus() {
        let plain = score_of("code review", "code-review", "code review");
        let labeled = score_of("review: code review", "code-review", "code review");
        assert!(
            (plain - labeled).abs() < 1e-9,
            "plain={plain} labeled={labeled}"
        );
    }

    #[test]
    fn acronym_synonyms_match_case_insensitively() {
        let rows = vec![fixture("pptx", "create presentation decks and slides")];
        let hits = bm25_rank("PPT", &rows);
        assert_eq!(hits.first().map(|h| h.id.as_str()), Some("pptx"));
    }

    #[test]
    fn synonyms_do_not_match_inside_words() {
        let rows = vec![fixture("docx", "create word documents")];
        let hits = bm25_rank("use docker", &rows);
        assert!(
            hits.is_empty(),
            "unexpected hits: {:?}",
            hits.iter().map(|h| &h.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn coverage_counts_words_not_inflections() {
        let plain = score_of("bug", "bug-skill", "bug tracking");
        let plural = score_of("bugs", "bug-skill", "bug tracking");
        assert!(
            (plain - plural).abs() < 1e-9,
            "plain={plain} plural={plural}"
        );
    }

    #[test]
    fn english_stems_handle_doubled_consonants_and_silent_e() {
        assert!(tokenize("debugging").contains(&"debug".to_string()));
        assert!(tokenize("running").contains(&"run".to_string()));
        assert!(tokenize("planning").contains(&"plan".to_string()));
        assert!(tokenize("parsing").contains(&"parse".to_string()));
        assert!(!tokenize("using").contains(&"us".to_string()));
        assert!(tokenize("vulnerabilities").contains(&"vulnerability".to_string()));
        assert!(!tokenize("vulnerabilities").contains(&"vulnerabilitie".to_string()));
    }

    #[test]
    fn generic_use_is_a_stopword() {
        let q = build_query("use docker").weights;
        assert!(!q.contains_key("use"));
        assert!(q.contains_key("docker"));
    }

    #[test]
    fn git_workflow_aliases_cover_squash() {
        let aliases = load_aliases();
        assert!(aliases
            .get("git-workflow-and-versioning")
            .map(|list| list.iter().any(|a| a.contains("squash")))
            .unwrap_or(false));
    }

    fn temp_root(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "byeoljari-{tag}-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_skill(root: &Path, rel: &str, name: &str, desc: &str) {
        let dir = root.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {desc}\n---\n"),
        )
        .unwrap();
    }

    #[test]
    fn discovers_flat_nested_and_skips_special_dirs() {
        let root = temp_root("discover");
        std::fs::write(
            root.join("flat.md"),
            "---\nname: flat\ndescription: flat skill\n---\n",
        )
        .unwrap();
        write_skill(&root, "group/nested", "nested", "nested skill");
        write_skill(&root, "with-child", "with-child", "parent skill");
        write_skill(&root, "with-child/inner", "inner", "inner skill");
        write_skill(&root, ".hidden", "hidden", "hidden skill");
        write_skill(&root, "node_modules/pkg", "pkg", "pkg skill");

        let ids: Vec<String> = discover_skill_files(&root)
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert!(ids.contains(&"flat".to_string()));
        assert!(ids.contains(&"nested".to_string()));
        assert!(ids.contains(&"with-child".to_string()));
        assert!(!ids.contains(&"inner".to_string()));
        assert!(!ids.contains(&"hidden".to_string()));
        assert!(!ids.contains(&"pkg".to_string()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn later_roots_override_duplicate_ids() {
        let a = temp_root("root-a");
        let b = temp_root("root-b");
        write_skill(&a, "dup", "dup", "from a");
        write_skill(&b, "dup", "dup", "from b");

        let rows = load_skills(&[a.clone(), b.clone()]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].description, "from b");

        let rows = load_skills(&[b.clone(), a.clone()]);
        assert_eq!(rows[0].description, "from a");

        std::fs::remove_dir_all(a).unwrap();
        std::fs::remove_dir_all(b).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinked_skill_directories() {
        use std::os::unix::fs::symlink;
        let root = temp_root("symlink-root");
        let target = temp_root("symlink-target");
        write_skill(&target, "real", "real", "real skill");
        symlink(target.join("real"), root.join("linked")).unwrap();

        let ids: Vec<String> = discover_skill_files(&root)
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert!(!ids.contains(&"linked".to_string()));

        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(target).unwrap();
    }

    #[test]
    fn frontmatter_allows_trailing_space_on_closing_delimiter() {
        let text = "---\nname: x\ndescription: y\n---  \n\n# body\n";
        assert_eq!(
            parse_frontmatter(text),
            Some("name: x\ndescription: y\n")
        );
    }

    #[test]
    fn frontmatter_closes_only_on_a_delimiter_line() {
        assert_eq!(
            parse_frontmatter("---\ndescription: |\n  ---\n  body\n---\n"),
            Some("description: |\n  ---\n  body\n")
        );
        assert_eq!(
            parse_frontmatter("---\nname: x\n---extra\n---\n"),
            Some("name: x\n---extra\n")
        );
    }

    #[test]
    fn plain_multiline_description_folds_indented_lines() {
        let root = temp_root("multiline");
        std::fs::create_dir_all(root.join("x")).unwrap();
        std::fs::write(
            root.join("x").join("SKILL.md"),
            "---\nname: x\ndescription: line one\n  line two\n  line three\n---\n",
        )
        .unwrap();
        let rows = load_skills(&[root.clone()]);
        assert_eq!(rows[0].description, "line one line two line three");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn frontmatter_body_skips_the_closing_delimiter() {
        let text = "---\nname: x\ndescription: y\n---  \n\n# Body\n";
        assert_eq!(frontmatter_body(text), Some("\n# Body\n"));
    }

    #[test]
    fn load_skill_returns_body_base_and_files() {
        let root = temp_root("load");
        std::fs::create_dir_all(root.join("demo").join("references")).unwrap();
        std::fs::write(
            root.join("demo").join("SKILL.md"),
            "---\nname: Demo\ndescription: demo skill\n---\n\n# Demo\n\nFollow me.\n",
        )
        .unwrap();
        std::fs::write(
            root.join("demo").join("references").join("guide.md"),
            "guide",
        )
        .unwrap();

        let loaded = load_skill("demo", &[root.clone()]).unwrap();
        assert_eq!(loaded.id, "demo");
        assert_eq!(loaded.name, "Demo");
        assert_eq!(loaded.base, root.join("demo"));
        assert!(!loaded.hidden);
        assert!(loaded.body.contains("# Demo"));
        assert!(!loaded.body.contains("description:"));
        assert!(loaded.files.contains(&"references/guide.md".to_string()));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn load_skill_includes_hidden_skills_and_rejects_unknown_ids() {
        let root = temp_root("load-hidden");
        std::fs::create_dir_all(root.join("hidden")).unwrap();
        std::fs::write(
            root.join("hidden").join("SKILL.md"),
            "---\nname: Hidden\ndescription: hidden\ndisable-model-invocation: true\n---\nbody\n",
        )
        .unwrap();

        let loaded = load_skill("hidden", &[root.clone()]).unwrap();
        assert!(loaded.hidden);
        assert!(load_skill("missing", &[root.clone()]).is_err());

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn load_skill_flat_markdown_has_no_supporting_files() {
        let root = temp_root("load-flat");
        std::fs::write(
            root.join("flat.md"),
            "---\nname: Flat\ndescription: flat skill\n---\nbody\n",
        )
        .unwrap();
        let loaded = load_skill("flat", &[root.clone()]).unwrap();
        assert!(loaded.files.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    fn skill_row(id: &str, name: &str, description: &str) -> Skill {
        Skill {
            id: id.to_string(),
            name: name.to_string(),
            description: description.to_string(),
            hidden: false,
            file: PathBuf::from(format!("/tmp/{id}/SKILL.md")),
            id_tokens: tokenize(&id.replace(['-', '_'], " ")).into_iter().collect(),
            name_tokens: tokenize(name).into_iter().collect(),
            alias_tokens: HashSet::new(),
            desc_tokens: tokenize(description).into_iter().collect(),
            desc_lower: description.to_lowercase(),
        }
    }

    #[test]
    fn generic_marketing_terms_do_not_decide_the_ranking() {
        let rows = vec![
            skill_row(
                "vercel-react-best-practices",
                "vercel react best practices",
                "React and Next.js performance optimization guidelines.",
            ),
            skill_row(
                "doc-coauthoring",
                "doc coauthoring",
                "Guide users through co-authoring documentation and framework comparisons.",
            ),
        ];
        let hits = bm25_rank("research: documentation framework comparison best practices", &rows);
        assert_ne!(
            hits[0].id, "vercel-react-best-practices",
            "top={}",
            hits[0].id
        );
    }

    #[test]
    fn korean_terms_are_not_expanded_to_english() {
        let rows = vec![skill_row("debugging", "debugging", "Debug failing tests.")];
        let hits = bm25_rank("디버깅", &rows);
        assert!(hits.is_empty(), "hits={hits:?}");
    }

    #[test]
    fn contains_hangul_detects_korean_only() {
        assert!(contains_hangul("다크모드 색이 이상해요"));
        assert!(!contains_hangul("dark mode colors"));
    }

    #[test]
    fn english_query_passes() {
        assert!(ensure_english("review jwt validation logic").is_ok());
        assert!(ensure_english("PPT").is_ok());
    }

    #[test]
    fn korean_query_is_rejected() {
        let err = ensure_english("이 답변에 대한 의견을 정리해줘").unwrap_err();
        assert_eq!(err, "English keywords only — translate the task first.");
    }

    #[test]
    fn decomposed_hangul_is_rejected() {
        // NFD "검증": compatibility/decomposed Jamo, not a precomposed syllable.
        let nfd = "JWT \u{1100}\u{1165}\u{11B8}";
        let err = ensure_english(nfd).unwrap_err();
        assert_eq!(err, "English keywords only — translate the task first.");
    }

    #[test]
    fn compatibility_jamo_is_rejected() {
        assert!(ensure_english("review \u{3131}\u{314F}").is_err());
    }

    #[test]
    fn mixed_query_is_rejected() {
        assert!(ensure_english("JWT 검증 리뷰").is_err());
    }

    #[test]
    fn accented_latin_is_not_rejected() {
        assert!(ensure_english("café menu design").is_ok());
    }

    #[test]
    fn empty_query_is_rejected() {
        assert!(ensure_english("   ").is_err());
    }

    #[test]
    fn missing_units_reports_words_no_skill_covers() {
        let rows = vec![
            skill_row("pdf", "pdf", "Extract text from PDF files."),
            skill_row("pptx", "pptx", "Create PowerPoint presentations."),
        ];
        let missing = missing_units("helm pdf deployment", &rows);
        assert!(missing.contains(&"helm".to_string()), "missing={missing:?}");
        assert!(
            missing.contains(&"deployment".to_string()),
            "missing={missing:?}"
        );
        assert!(!missing.contains(&"pdf".to_string()), "missing={missing:?}");
    }

    #[test]
    fn parse_synonyms_builds_relations_and_skips_invalid() {
        let groups = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["categorize","classify"]},
          {"relation":"related","members":["flaky","intermittent"]},
          {"relation":"bogus","members":["a","b"]},
          {"relation":"variant","members":["only"]},
          {"relation":"variant","members":["one two three four five","other"]}
        ]}"#);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].relation, SynonymRelation::Equivalent);
        assert_eq!(groups[1].relation, SynonymRelation::Related);
        assert_eq!(groups[0].members.len(), 2);
        assert_eq!(groups[0].members[0].words, vec!["categorize".to_string()]);
        assert!(groups[0].members[1].tokens.contains(&"classify".to_string()));
    }

    #[test]
    fn malformed_synonym_json_is_empty() {
        assert!(parse_synonyms("not json").is_empty());
        assert!(parse_synonyms(r#"{"groups":"nope"}"#).is_empty());
    }

    fn unit_for(word: &str) -> QueryUnit {
        QueryUnit {
            word: word.to_string(),
            tokens: tokenize(word).into_iter().map(|t| (t, 1.0)).collect(),
        }
    }

    #[test]
    fn synonym_expansion_uses_unit_budget_and_preserves_original() {
        let p = build_query("categorize");
        assert_eq!(p.weights.get("categorize"), Some(&1.0));
        let base: HashSet<String> = tokenize("categorize").into_iter().collect();
        let expanded: Vec<f64> = p.weights.iter()
            .filter(|(t, _)| !base.contains(*t))
            .map(|(_, w)| *w)
            .collect();
        assert!(!expanded.is_empty());
        for w in &expanded {
            assert!(*w > 0.0 && *w < 1.0);
        }
        let sum: f64 = expanded.iter().sum();
        assert!((sum - SYNONYM_WEIGHT_BUDGET).abs() < 1e-9);
    }

    #[test]
    fn synonym_budget_is_independent_of_group_size() {
        let small = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["flaky","intermittent"]}
        ]}"#);
        let large = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["flaky","intermittent","sporadic","unstable"]}
        ]}"#);
        let base: HashSet<String> = tokenize("flaky").into_iter().collect();
        let mut a = vec![unit_for("flaky")];
        let mut b = vec![unit_for("flaky")];
        apply_synonym_expansions(&mut a, &small);
        apply_synonym_expansions(&mut b, &large);
        let sum = |u: &QueryUnit| -> f64 {
            u.tokens.iter().filter(|(t, _)| !base.contains(t)).map(|(_, w)| *w).sum()
        };
        assert!((sum(&a[0]) - SYNONYM_WEIGHT_BUDGET).abs() < 1e-9);
        assert!((sum(&b[0]) - SYNONYM_WEIGHT_BUDGET).abs() < 1e-9);
    }

    #[test]
    fn related_groups_are_not_expanded() {
        let lex = parse_synonyms(r#"{"groups":[
          {"relation":"related","members":["flaky","intermittent"]}
        ]}"#);
        let mut units = vec![unit_for("flaky")];
        let before = units[0].tokens.clone();
        apply_synonym_expansions(&mut units, &lex);
        assert_eq!(units[0].tokens, before);
        assert!(!build_query("flaky").weights.contains_key("intermittent"));
    }

    #[test]
    fn synonym_expansion_is_one_hop_only() {
        let lex = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["flaky","intermittent"]},
          {"relation":"equivalent","members":["intermittent","unstable"]}
        ]}"#);
        let mut units = vec![unit_for("flaky")];
        apply_synonym_expansions(&mut units, &lex);
        assert!(units[0].tokens.iter().any(|(t, _)| t == "intermittent"));
        assert!(!units[0].tokens.iter().any(|(t, _)| t == "unstable"));
    }

    #[test]
    fn phrase_synonym_matches_longest_and_suppresses_overlap() {
        let lex = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["dark mode","dark theme"]},
          {"relation":"equivalent","members":["mode","style"]}
        ]}"#);
        let mut units = vec![unit_for("dark"), unit_for("mode")];
        apply_synonym_expansions(&mut units, &lex);
        let all: HashSet<String> = units.iter()
            .flat_map(|u| u.tokens.iter().map(|(t, _)| t.clone()))
            .collect();
        assert!(all.contains("theme"));
        assert!(!all.contains("style"), "overlapping single-token match must be suppressed");
    }

    #[test]
    fn phrase_partial_match_and_expanded_phrase_do_not_chain() {
        let lex = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["dark mode","dark theme"]},
          {"relation":"equivalent","members":["mode","style"]}
        ]}"#);
        let mut partial = vec![unit_for("dark")];
        apply_synonym_expansions(&mut partial, &lex);
        assert!(!partial[0].tokens.iter().any(|(t, _)| t == "theme"));

        let mut expanded = vec![unit_for("dark"), unit_for("theme")];
        apply_synonym_expansions(&mut expanded, &lex);
        let all: HashSet<String> = expanded.iter()
            .flat_map(|u| u.tokens.iter().map(|(t, _)| t.clone()))
            .collect();
        assert!(!all.contains("style"), "newly added mode token must not trigger another group");
    }

    #[test]
    fn duplicate_expansion_tokens_are_inserted_once() {
        let lex = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["flaky","intermittent","sporadic"]},
          {"relation":"equivalent","members":["flaky","intermittent"]}
        ]}"#);
        let base: HashSet<String> = tokenize("flaky").into_iter().collect();
        let mut units = vec![unit_for("flaky")];
        apply_synonym_expansions(&mut units, &lex);
        let count = units[0].tokens.iter().filter(|(t, _)| t == "intermittent").count();
        assert_eq!(count, 1);
        let sum: f64 = units[0].tokens.iter()
            .filter(|(t, _)| !base.contains(t))
            .map(|(_, w)| *w)
            .sum();
        assert!((sum - SYNONYM_WEIGHT_BUDGET).abs() < 1e-9);
    }

    #[test]
    fn group_order_does_not_change_expansion() {
        let lex = parse_synonyms(r#"{"groups":[
          {"relation":"equivalent","members":["flaky","intermittent","sporadic"]},
          {"relation":"equivalent","members":["flaky","unstable"]}
        ]}"#);
        let rev: Vec<SynonymGroup> = lex.iter().cloned().rev().collect();
        let mut a = vec![unit_for("flaky")];
        let mut b = vec![unit_for("flaky")];
        apply_synonym_expansions(&mut a, &lex);
        apply_synonym_expansions(&mut b, &rev);
        let sorted = |u: &QueryUnit| {
            let mut v = u.tokens.clone();
            v.sort_by(|x, y| x.0.cmp(&y.0));
            v
        };
        assert_eq!(sorted(&a[0]), sorted(&b[0]));
    }

    #[test]
    fn direct_match_outranks_synonym_only_match() {
        let rows = vec![
            fixture("direct", "categorize items"),
            fixture("synonym", "classify items"),
        ];
        let hits = bm25_rank("categorize items", &rows);
        assert_eq!(hits[0].id, "direct");
        assert!(hits.iter().any(|h| h.id == "synonym"));
    }

    #[test]
    fn synonym_only_match_counts_unit_as_covered() {
        let rows = vec![fixture("x", "classify items")];
        assert!(missing_units("categorize", &rows).is_empty());
        assert_eq!(bm25_rank("categorize", &rows)[0].coverage, 1.0);
    }

    #[test]
    fn existing_abbrev_label_and_alias_weights_unchanged() {
        let abbrev = build_query("ppt");
        assert_eq!(abbrev.weights.get("pptx"), Some(&1.0));
        let label = build_query("marketing: categorize ads");
        assert_eq!(label.weights.get("marketing"), Some(&0.6));
        assert_eq!(label.weights.get("categorize"), Some(&1.0));
        let aliases = load_aliases();
        assert!(aliases.get("git-workflow-and-versioning").map(|l| l.iter().any(|a| a.contains("squash"))).unwrap_or(false));
    }

    #[test]
    fn repeated_queries_return_identical_ranking() {
        let rows = vec![
            fixture("direct", "categorize items"),
            fixture("synonym", "classify items"),
        ];
        let first: Vec<String> = bm25_rank("categorize items", &rows).into_iter().map(|h| h.id).collect();
        for _ in 0..10 {
            let again: Vec<String> = bm25_rank("categorize items", &rows).into_iter().map(|h| h.id).collect();
            assert_eq!(first, again);
        }
    }

    #[test]
    fn empty_lexicon_is_a_noop() {
        let mut units = vec![unit_for("flaky")];
        let before = units[0].tokens.clone();
        apply_synonym_expansions(&mut units, &[]);
        assert_eq!(units[0].tokens, before);
    }

    #[test]
    fn korean_is_still_rejected() {
        assert!(ensure_english("리뷰 jwt").is_err());
        assert!(ensure_english("review jwt").is_ok());
    }

    #[test]
    fn bundled_synonyms_are_valid() {
        let groups = synonyms();
        assert!(groups.len() >= 12, "seed lexicon too small: {}", groups.len());
        assert!(groups.iter().filter(|g| g.relation.active()).count() >= 4);
        assert!(groups.iter().any(|g| g.relation == SynonymRelation::Equivalent));
        assert!(groups.iter().any(|g| g.relation == SynonymRelation::Variant));
        assert!(groups.iter().any(|g| g.relation == SynonymRelation::Related));
        for g in groups {
            assert!((2..=MAX_SYNONYM_GROUP_MEMBERS).contains(&g.members.len()));
            let mut seen = HashSet::new();
            for m in &g.members {
                assert!(!m.words.is_empty() && m.words.len() <= MAX_SYNONYM_TERM_WORDS);
                assert!(!m.tokens.is_empty());
                for w in &m.words {
                    assert!(w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
                    assert!(!STOP.contains(&w.as_str()) && char_len(w) >= 2);
                }
                assert!(seen.insert(m.words.join(" ")), "duplicate term in group");
            }
        }
    }
}

