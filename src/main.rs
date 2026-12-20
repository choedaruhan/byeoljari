//! byeoljari - find the right agent skill for the task, and load only that one.

mod catalog;
mod eval;
mod judge;
mod label;
mod opencode_config;
mod recommend;
mod search;
mod visibility;

use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use opencode_config::ConfigWarning;
use search::{contains_hangul, default_roots, search};

fn main() -> ExitCode {
    install_broken_pipe_hook();
    match std::panic::catch_unwind(run) {
        Ok(code) => code,
        // A closed downstream pipe (`byeol status | head`) is a normal way for
        // the consumer to say "enough", not a bug. `panic!` from `println!` on
        // EPIPE already unwound, so unwinding has run and exiting 0 is safe.
        Err(payload) if is_broken_pipe(payload.as_ref()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(101), // preserve the default panic exit code
    }
}

/// Recognizes the payloads std uses when `println!`/`eprintln!` hit EPIPE.
///
/// This matches on std's panic message text because std does not expose a
/// typed error for print failures. The integration test in
/// `tests/broken_pipe_cli.rs` fails loudly if std ever rewords it.
fn is_broken_pipe(payload: &(dyn std::any::Any + Send)) -> bool {
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("");
    message.starts_with("failed printing to stdout: Broken pipe")
        || message.starts_with("failed printing to stderr: Broken pipe")
}

/// Silences only the broken-pipe panics; every other panic keeps the default hook.
fn install_broken_pipe_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if is_broken_pipe(info.payload()) {
            return;
        }
        previous(info);
    }));
}

fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("help");
    let rest = if args.is_empty() { &[][..] } else { &args[1..] };

    match command {
        "version" | "-v" | "--version" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "help" | "-h" | "--help" => {
            print_help();
            ExitCode::SUCCESS
        }
        "find" | "f" => run_find(rest),
        "recommend" | "r" => run_recommend(rest),
        "load" | "l" => run_load(rest),
        "status" => run_status(rest),
        "eval" => run_eval(rest),
        "stats" => run_stats(rest),
        "misses" => run_misses(rest),
        "label" => run_label(rest),
        other => {
            eprintln!("byeol: unknown command \"{other}\". Run \"byeol help\".");
            ExitCode::from(2)
        }
    }
}

fn print_help() {
    let roots = default_roots();
    let library = if roots.is_empty() {
        "(none)".to_string()
    } else {
        roots
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n  ")
    };
    println!(
        "byeoljari {} - find the right skill for the task

usage:
  byeol find \"<task>\" [--limit 5] [--json] [--all] [--root <path>]...
  byeol recommend \"<task>\" [--limit 5] [--judge [--judge-cmd <cmd>]] [--judge-topk 20] [--root <path>]...
  byeol load <id> [--json] [--root <path>]...
  byeol status [--json] [--root <path>]...
  byeol eval [--verbose] [--json] [--set <name>|--file <path>] [--save <path> [--force]] [--root <path>]...
  byeol stats [--json]
  byeol misses [--json] [--limit 20]
  byeol label --list|--stats|--sample N|--export [--include-duplicates]|--interactive [...]
  byeol label <event_id> --verdict <v> [--issue <i>] [--skills a,b] [--note \"...\"] [--scope event|group]
  byeol version

library:
  {library}",
        env!("CARGO_PKG_VERSION")
    );
}

fn value_of<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn roots_from_with_warnings(args: &[String]) -> (Vec<PathBuf>, Vec<ConfigWarning>) {
    let mut roots = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--root"
            && let Some(v) = args.get(i + 1)
        {
            roots.push(PathBuf::from(v));
            i += 1;
        }
        i += 1;
    }
    if roots.is_empty() {
        search::default_roots_with_warnings()
    } else {
        (roots, Vec::new())
    }
}

fn roots_from(args: &[String]) -> Vec<PathBuf> {
    let (roots, warnings) = roots_from_with_warnings(args);
    for warning in warnings {
        eprintln!("{warning}");
    }
    roots
}

fn validate_args(
    args: &[String],
    allowed: &[&str],
    valued: &[&str],
    allow_positional: bool,
) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg.starts_with("--") {
            if !allowed.contains(&arg.as_str()) {
                return Err(format!("unknown option \"{arg}\""));
            }
            if valued.contains(&arg.as_str()) {
                match args.get(i + 1) {
                    Some(value) if !value.is_empty() && !value.starts_with("--") => i += 1,
                    _ => return Err(format!("option \"{arg}\" needs a value")),
                }
            }
        } else if !allow_positional {
            return Err(format!("unexpected argument \"{arg}\""));
        }
        i += 1;
    }
    Ok(())
}

fn limit_from(args: &[String]) -> Result<usize, String> {
    match value_of(args, "--limit") {
        None => Ok(5),
        Some(value) => match value.parse::<usize>() {
            Ok(n) if n > 0 => Ok(n),
            _ => Err(format!(
                "invalid --limit \"{value}\" (expected a positive integer)"
            )),
        },
    }
}

fn positional_query(args: &[String], valued: &[&str]) -> String {
    let mut parts = Vec::new();
    let mut skip = false;
    for (i, a) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if valued.contains(&a.as_str()) {
            skip = i + 1 < args.len();
            continue;
        }
        if a.starts_with("--") {
            continue;
        }
        parts.push(a.clone());
    }
    parts.join(" ").trim().to_string()
}

/// Return only real positionals: non-flag arguments that are not the value of a
/// valued flag. Used where a bogus joined string would hide a stray argument.
fn positional_args(args: &[String], valued: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg.starts_with("--") {
            if valued.contains(&arg) {
                i += 1; // skip the flag's value
            }
        } else {
            out.push(arg.to_string());
        }
        i += 1;
    }
    out
}

fn run_find(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &["--limit", "--json", "--all", "--root"],
        &["--limit", "--root"],
        true,
    ) {
        eprintln!("byeol find: {e}");
        return ExitCode::from(2);
    }
    let limit = match limit_from(args) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("byeol find: {e}");
            return ExitCode::from(2);
        }
    };
    let show_all = args.iter().any(|a| a == "--all");
    let json_out = args.iter().any(|a| a == "--json");
    let roots = roots_from(args);

    let query = positional_query(args, &["--limit", "--root"]);
    if query.is_empty() {
        eprintln!("byeol find: missing query, e.g. byeol find \"fix a flaky test\"");
        return ExitCode::from(2);
    }
    if let Err(e) = search::ensure_english(&query) {
        eprintln!("byeol find: {e}");
        return ExitCode::from(2);
    }

    let (rows, hits) = search(&query, if show_all { usize::MAX } else { limit }, &roots);
    let hidden = rows.iter().filter(|s| s.hidden).count();
    log_query(&query, &hits);

    if json_out {
        let results: Vec<_> = hits
            .iter()
            .map(|h| {
                json!({
                    "id": h.id,
                    "name": h.name,
                    "score": round_score(h.score),
                    "coverage": round_score(h.coverage),
                    "bestField": h.best_field,
                    "matched": h.matched.iter().take(8).collect::<Vec<_>>(),
                    "description": h.description.chars().take(160).collect::<String>(),
                    "hidden": h.hidden,
                })
            })
            .collect();
        let payload = json!({
            "query": query,
            "roots": roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "totalSkills": rows.len(),
            "hidden": hidden,
            "results": results,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return ExitCode::SUCCESS;
    }

    println!("query: {query}");
    println!(
        "library: {} skills ({} hidden, {} visible)",
        rows.len(),
        hidden,
        rows.len().saturating_sub(hidden)
    );
    println!(
        "roots: {}",
        roots
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!();
    if hits.is_empty() {
        println!("no match. Proceed without a skill.");
        return ExitCode::SUCCESS;
    }
    for (i, h) in hits.iter().enumerate() {
        let desc: String = h.description.split_whitespace().collect::<Vec<_>>().join(" ");
        let desc: String = desc.chars().take(120).collect();
        println!(
            "{}. {}  (score {:.1}{})",
            i + 1,
            h.id,
            h.score,
            if h.hidden { ", hidden" } else { "" }
        );
        println!("   {desc}");
        println!(
            "   matched: {}",
            h.matched.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        );
    }
    ExitCode::SUCCESS
}

/// Find an executable on PATH.
fn on_path(name: &str) -> Option<String> {
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {name}"))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!path.is_empty()).then_some(path)
}

/// Resolve the judge command, most explicit first:
///
/// 1. `--judge-cmd <cmd>`
/// 2. `BYEOL_JUDGE_CMD`
/// 3. `byeol-judge-jev` on PATH
/// 4. `byeol-judge-local` on PATH
///
/// `--judge` alone asks for this default chain. Without `--judge` (and without
/// `--judge-cmd`) no judge runs and `recommend` stays lexical and offline.
fn judge_from(args: &[String]) -> Result<Option<judge::JudgeConfig>, String> {
    let explicit = value_of(args, "--judge-cmd").map(str::to_string);
    let requested = explicit.is_some() || args.iter().any(|a| a == "--judge");
    if !requested {
        return Ok(None);
    }
    let command = match explicit {
        Some(c) => c,
        None => {
            let env = std::env::var("BYEOL_JUDGE_CMD").ok().filter(|v| !v.trim().is_empty());
            env.or_else(|| on_path("byeol-judge-jev"))
                .or_else(|| on_path("byeol-judge-local"))
                .ok_or(
                    "no judge configured: pass --judge-cmd, set BYEOL_JUDGE_CMD, \
or install byeol-judge-jev / byeol-judge-local on PATH (scripts/install-judge-wrappers.sh)",
                )?
        }
    };
    let topk = match value_of(args, "--judge-topk") {
        None => 20,
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("invalid --judge-topk \"{v}\" (expected a positive integer)"))?,
    };
    let timeout_ms = match value_of(args, "--judge-timeout") {
        None => 10_000,
        Some(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("invalid --judge-timeout \"{v}\" (expected milliseconds)"))?,
    };
    Ok(Some(judge::JudgeConfig {
        command,
        timeout_ms,
        topk,
    }))
}

fn run_recommend(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &["--limit", "--root", "--judge", "--judge-cmd", "--judge-topk", "--judge-timeout", "--judge-log"],
        &["--limit", "--root", "--judge-cmd", "--judge-topk", "--judge-timeout", "--judge-log"],
        true,
    ) {
        eprintln!("byeol recommend: {e}");
        return ExitCode::from(2);
    }
    let limit = match limit_from(args) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("byeol recommend: {e}");
            return ExitCode::from(2);
        }
    };
    let roots = roots_from(args);
    let judge_cfg = match judge_from(args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("byeol recommend: {e}");
            return ExitCode::from(2);
        }
    };
    let query = positional_query(
        args,
        &[
            "--limit",
            "--root",
            "--judge-cmd",
            "--judge-topk",
            "--judge-timeout",
            "--judge-log",
        ],
    );
    if query.is_empty() {
        eprintln!("byeol recommend: missing query, e.g. byeol recommend \"review jwt\"");
        return ExitCode::from(2);
    }
    if let Err(e) = search::ensure_english(&query) {
        eprintln!("byeol recommend: {e}");
        return ExitCode::from(2);
    }

    let started = std::time::Instant::now();
    let rec = recommend::recommend(&query, limit, &roots, judge_cfg.as_ref());
    let mut payload = recommend::to_json(&rec);
    payload["took_ms"] = json!(started.elapsed().as_millis() as u64);
    let pairs: Vec<(String, f64)> = rec
        .recommended
        .iter()
        .map(|c| (c.id.clone(), c.score))
        .collect();
    log_pairs(&query, &pairs, "recommend");
    if let Some(path) = judge_log_path(args) {
        let report = rec.judge.as_ref();
        let top = rec.recommended.first();
        let line = json!({
            "ts": now_secs(),
            "query": query,
            "applied": report.map(|r| r.applied).unwrap_or(false),
            "fallback": report.map(|r| !r.applied).unwrap_or(true),
            "contradiction": report.map(|r| r.contradiction).unwrap_or(false),
            "none": report.and_then(|r| r.none),
            "none_from_candidates": report.and_then(|r| r.none_from_candidates),
            "candidate_count": rec.pool.len(),
            "latency_ms": started.elapsed().as_millis() as u64,
            "top_result": top.map(|c| c.id.clone()),
            "top_relevance": report.and_then(|r| {
                r.verdicts
                    .iter()
                    .find(|v| Some(&v["id"].as_str().unwrap_or("").to_string()) == top.map(|c| &c.id))
                    .and_then(|v| v.get("relevance"))
                    .and_then(|v| v.as_f64())
            }),
            "error": report.and_then(|r| r.error.clone()),
            "retrieval": {"method": "bm25", "candidates": rec.pool},
            "final_ranking": rec.recommended.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
        });
        log_judge(&path, &line);
    }
    println!("{}", serde_json::to_string_pretty(&payload).unwrap());
    ExitCode::SUCCESS
}

fn run_load(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(args, &["--json", "--root"], &["--root"], true) {
        eprintln!("byeol load: {e}");
        return ExitCode::from(2);
    }

    let mut ids = Vec::new();
    let mut skip = false;
    for (i, arg) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if arg == "--root" {
            skip = i + 1 < args.len();
            continue;
        }
        if arg.starts_with("--") {
            continue;
        }
        ids.push(arg.as_str());
    }
    if ids.len() != 1 {
        eprintln!("byeol load: expected exactly one skill id, e.g. byeol load security-audit");
        return ExitCode::from(2);
    }

    let roots = roots_from(args);
    let loaded = match search::load_skill(ids[0], &roots) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("byeol load: {e}");
            return ExitCode::from(2);
        }
    };

    log_load(&loaded.id);

    if args.iter().any(|a| a == "--json") {
        let payload = json!({
            "id": loaded.id,
            "name": loaded.name,
            "description": loaded.description,
            "hidden": loaded.hidden,
            "base": loaded.base.display().to_string(),
            "files": loaded.files,
            "body": loaded.body,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return ExitCode::SUCCESS;
    }

    println!("skill: {}", loaded.id);
    println!("name: {}", loaded.name);
    println!("base: {}", loaded.base.display());
    if loaded.hidden {
        println!("hidden: true");
    }
    if !loaded.files.is_empty() {
        println!("files:");
        for file in &loaded.files {
            println!("  {file}");
        }
    }
    println!("---");
    println!("{}", loaded.body);
    ExitCode::SUCCESS
}

const UNMANAGED_SOURCES: &[(&str, bool)] = &[
    (".hermes/skills", false),
    (".claude/plugins", false),
    (".cache/opencode/npm", true),
];

#[derive(Debug, PartialEq)]
struct UnmanagedSource {
    count: usize,
    path: PathBuf,
    ephemeral: bool,
}

fn unmanaged_sources(home: &Path, roots: &[PathBuf]) -> Vec<UnmanagedSource> {
    let mut out = Vec::new();
    for (rel, ephemeral) in UNMANAGED_SOURCES {
        let path = home.join(rel);
        if !path.is_dir() {
            continue;
        }
        // Already covered by an explicit root (or contains one): not unmanaged.
        if roots
            .iter()
            .any(|r| path.starts_with(r) || r.starts_with(&path))
        {
            continue;
        }
        let count = search::count_skill_files(&path);
        if count == 0 {
            continue;
        }
        out.push(UnmanagedSource {
            count,
            path,
            ephemeral: *ephemeral,
        });
    }
    out
}

fn status_payload(
    skills: usize,
    definitions: usize,
    hidden: usize,
    visible: usize,
    hash: &str,
    roots: &[(String, usize)],
    duplicates: &[String],
) -> serde_json::Value {
    json!({
        "skills": skills,
        "definitions": definitions,
        "hidden": hidden,
        "visible": visible,
        "catalog_hash": hash,
        "roots": roots
            .iter()
            .map(|(path, skills)| json!({"path": path, "skills": skills}))
            .collect::<Vec<_>>(),
        "duplicates": duplicates,
    })
}

fn run_status(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(args, &["--json", "--root"], &["--root"], false) {
        eprintln!("byeol status: {e}");
        return ExitCode::from(2);
    }
    let (roots, warnings) = roots_from_with_warnings(args);
    for warning in &warnings {
        eprintln!("{warning}");
    }
    if roots.is_empty() {
        eprintln!("byeol status: no skill roots found.");
        return ExitCode::from(1);
    }
    let s = visibility::status(&roots);
    let catalog = catalog::info(&search::load_skills(&roots));
    if args.iter().any(|a| a == "--json") {
        let roots: Vec<(String, usize)> = s
            .roots
            .iter()
            .map(|r| (r.path.display().to_string(), r.skills))
            .collect();
        let mut payload = status_payload(
            s.total,
            s.definitions,
            s.self_hidden,
            s.visible,
            &catalog.hash,
            &roots,
            &s.duplicates,
        );
        if !warnings.is_empty() {
            payload["warnings"] = json!(
                warnings
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            );
        }
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return ExitCode::SUCCESS;
    }
    println!("skills: {} effective ({} definitions)", s.total, s.definitions);
    println!("hidden by the skill itself: {}", s.self_hidden);
    println!("visible now: {}", s.visible);
    println!(
        "catalog: {} visible, hash {}",
        catalog.skill_count, catalog.hash
    );
    println!("roots:");
    for r in &s.roots {
        println!("  {:<4} {}", r.skills, r.path.display());
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let unmanaged = unmanaged_sources(Path::new(&home), &roots);
    if !unmanaged.is_empty() {
        println!("other skill sources (not managed):");
        for u in &unmanaged {
            let label = if u.ephemeral { "  (ephemeral)" } else { "" };
            println!("  {:<4} {}{}", u.count, u.path.display(), label);
        }
    }
    if !s.duplicates.is_empty() {
        println!("duplicate ids: {}", s.duplicates.join(", "));
    }
    ExitCode::SUCCESS
}

const EVAL_SETS: &[&str] = &[
    "heldout-en",
    "dev-en",
    "val-en",
    "fresh-en",
    "fresh2-en",
    "fresh2-plain",
    "fresh3-en",
    "fresh3-plain",
    "heldout-en-30",
    "real-en-40",
];

fn eval_text(set: &str) -> Option<&'static str> {
    Some(match set {
        "heldout-en" => {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/heldout-en.json"))
        }
        "dev-en" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/dev-en.json")),
        "val-en" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/val-en.json")),
        "fresh-en" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/fresh-en.json")),
        "fresh2-en" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/fresh2-en.json")),
        "fresh2-plain" => {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/fresh2-plain.json"))
        }
        "fresh3-en" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/fresh3-en.json")),
        "fresh3-plain" => {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/fresh3-plain.json"))
        }
        "heldout-en-30" => {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/heldout-en-30.json"))
        }
        "real-en-40" => {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/eval/real-en-40.json"))
        }
        _ => return None,
    })
}

/// `--set` and `--file` both choose where cases come from; only one may win.
fn eval_source_conflict(args: &[String]) -> bool {
    value_of(args, "--set").is_some() && value_of(args, "--file").is_some()
}

/// `--force` only exists to overwrite a `--save` target; alone it is ambiguous.
fn force_requires_save(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--force") && value_of(args, "--save").is_none() {
        return Err("--force requires --save".into());
    }
    Ok(())
}

/// Write a report atomically, refusing to clobber an existing file without `force`.
///
/// The temp file lives in the target's directory so the final `rename` stays on
/// one filesystem; any failure removes the temp and leaves the old report intact.
fn save_report(path: &Path, force: bool, json: &str) -> Result<(), String> {
    if path.exists() && !force {
        return Err(format!(
            "{} already exists (pass --force to overwrite)",
            path.display()
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err(format!("{}: {e}", parent.display()));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("report.json");
    let tmp = path.with_file_name(format!("{name}.tmp-{}", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, json) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", tmp.display()));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}

fn run_eval(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &[
            "--set",
            "--file",
            "--verbose",
            "--json",
            "--limit",
            "--root",
            "--save",
            "--force",
        ],
        &["--set", "--file", "--limit", "--root", "--save"],
        false,
    ) {
        eprintln!("byeol eval: {e}");
        return ExitCode::from(2);
    }
    if eval_source_conflict(args) {
        eprintln!("byeol eval: use only one of --set or --file");
        return ExitCode::from(2);
    }
    if let Err(e) = force_requires_save(args) {
        eprintln!("byeol eval: {e}");
        return ExitCode::from(2);
    }
    let dataset = match value_of(args, "--file") {
        Some(path) => {
            let stem = Path::new(path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            eval::dataset_meta(stem)
        }
        None => eval::dataset_meta(value_of(args, "--set").unwrap_or("dev-en")),
    };
    let cases: Vec<eval::Case> = match value_of(args, "--file") {
        Some(path) => {
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) => {
                    eprintln!("byeol eval: {path}: {e}");
                    return ExitCode::from(2);
                }
            };
            match eval::cases_from_json(&text) {
                Ok(cases) => cases,
                Err(e) => {
                    eprintln!("byeol eval: {path}: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        None => {
            // Embedded at build time so the installed binary does not depend on the repo.
            let set = value_of(args, "--set").unwrap_or("dev-en");
            let Some(text) = eval_text(set) else {
                eprintln!(
                    "byeol eval: unknown set \"{set}\" (one of: {})",
                    EVAL_SETS.join(", ")
                );
                return ExitCode::from(2);
            };
            match serde_json::from_str(text) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("byeol eval: invalid embedded eval data: {e}");
                    return ExitCode::from(2);
                }
            }
        }
    };
    let roots = roots_from(args);
    let unknown = eval::unknown_expectations(&cases, &roots);
    if !unknown.is_empty() {
        eprintln!(
            "warning: {} expected skill id(s) are not installed: {}",
            unknown.len(),
            unknown.join(", ")
        );
    }
    let limit = match limit_from(args) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("byeol eval: {e}");
            return ExitCode::from(2);
        }
    };

    let result = eval::run(&cases, limit, &roots, dataset);

    if let Some(path) = value_of(args, "--save") {
        let force = args.iter().any(|a| a == "--force");
        if let Err(e) = save_report(Path::new(path), force, &eval::report_json(&result, limit)) {
            eprintln!("byeol eval: {e}");
            return ExitCode::from(2);
        }
        eprintln!("saved: {path}");
    }

    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&result).unwrap());
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--verbose") {
        for r in &result.rows {
            println!("{} {}", if r.r5 { "✓" } else { "✗" }, r.query);
            println!("   got: {}", r.got.join(", "));
            println!("   expected any: {}", r.expect.join(", "));
        }
        println!();
    }
    let pct = |n: usize| format!("{:.1}%", n as f64 / result.total as f64 * 100.0);
    println!(
        "catalog: {} visible, {} hidden, hash {}",
        result.catalog.skill_count, result.catalog.hidden, result.catalog.hash
    );
    println!(
        "dataset: {} ({}, {}, {})",
        result.dataset.name,
        result.dataset.version.as_deref().unwrap_or("-"),
        result.dataset.status.as_deref().unwrap_or("-"),
        if result.dataset.frozen {
            "frozen"
        } else {
            "open"
        }
    );
    println!("cases: {}", result.total);
    if result.total == 0 {
        println!("no cases");
        return ExitCode::SUCCESS;
    }
    println!("precision@1: {}/{} ({})", result.p1, result.total, pct(result.p1));
    println!("recall@3:    {}/{} ({})", result.r3, result.total, pct(result.r3));
    println!("recall@5:    {}/{} ({})", result.r5, result.total, pct(result.r5));
    println!("mrr:         {:.3}", result.mrr);
    println!("ndcg@5:      {:.3}", result.ndcg5);

    if result.by_domain.len() > 1 || !result.by_domain.contains_key("all") {
        println!("\nby domain:");
        for (domain, s) in &result.by_domain {
            let p = |n: usize| format!("{:.0}%", n as f64 / s.total as f64 * 100.0);
            println!(
                "  {:<12} n={:<3} p@1={:<5} r@3={:<5} r@5={}",
                domain,
                s.total,
                p(s.p1),
                p(s.r3),
                p(s.r5)
            );
        }
    }
    ExitCode::SUCCESS
}

/// Where judge events go: `--judge-log`, else the default file, else nowhere.
fn judge_log_path(args: &[String]) -> Option<PathBuf> {
    if std::env::var("BYEOLJARI_NO_LOG").is_ok() {
        return None;
    }
    match value_of(args, "--judge-log") {
        Some(p) => Some(PathBuf::from(p)),
        None => Some(data_dir().join("judge.jsonl")),
    }
}

fn log_judge(path: &Path, entry: &serde_json::Value) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Logging must never break a recommendation.
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let _ = writeln!(file, "{entry}");
    }
}

fn data_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_DATA_HOME")
        && !x.is_empty()
    {
        return PathBuf::from(x).join("byeoljari");
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
        .join(".local")
        .join("share")
        .join("byeoljari")
}

fn log_query(query: &str, hits: &[search::Hit]) {
    let pairs: Vec<(String, f64)> = hits.iter().map(|h| (h.id.clone(), h.score)).collect();
    log_pairs(query, &pairs, "find");
}

fn round_score(score: f64) -> f64 {
    (score * 100.0).round() / 100.0
}

/// One log line for either search command. `command` is additive: lines
/// written before it existed still load, and readers ignore what they do not
/// know.
fn log_entry(
    query: &str,
    pairs: &[(String, f64)],
    command: &str,
    ts: u64,
) -> serde_json::Value {
    let top5: Vec<&str> = pairs.iter().take(5).map(|(id, _)| id.as_str()).collect();
    let scores: Vec<f64> = pairs.iter().take(5).map(|(_, s)| round_score(*s)).collect();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let event_id = label::new_event_id(nanos, std::process::id());
    json!({
        "ts": ts,
        "command": command,
        "query": query,
        "event_id": event_id,
        "query_key": label::query_key(Some(command), query),
        "query_norm": label::normalize_query(query),
        "results": pairs.len(),
        "top1": pairs.first().map(|(id, _)| id.clone()),
        "top1_score": pairs.first().map(|(_, s)| round_score(*s)),
        "top5": top5,
        "scores": scores,
    })
}

fn log_pairs(query: &str, pairs: &[(String, f64)], command: &str) {
    if std::env::var("BYEOLJARI_NO_LOG").is_ok() {
        return;
    }
    let path = data_dir().join("queries.jsonl");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let entry = log_entry(query, pairs, command, ts);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let _ = writeln!(file, "{entry}");
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_entry(id: &str, ts: u64) -> serde_json::Value {
    json!({
        "ts": ts,
        "id": id,
    })
}

fn log_load(id: &str) {
    if std::env::var("BYEOLJARI_NO_LOG").is_ok() {
        return;
    }
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let entry = load_entry(id, now_secs());
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("loads.jsonl"))
    {
        use std::io::Write;
        let _ = writeln!(file, "{entry}");
    }
}

fn read_jsonl(path: &Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

#[derive(Debug, PartialEq)]
struct LoadSummary {
    total: usize,
}

fn summarize_loads(rows: &[serde_json::Value]) -> LoadSummary {
    LoadSummary { total: rows.len() }
}

#[derive(Debug, PartialEq)]
struct StatsSummary {
    queries: usize,
    unique: usize,
    zero: usize,
    scored: usize,
    avg_top1_score: Option<f64>,
    top1: Vec<(String, usize)>,
    misses: Vec<(String, usize)>,
}

fn summarize(rows: &[serde_json::Value]) -> StatsSummary {
    let mut unique: HashSet<String> = HashSet::new();
    let mut picks: HashMap<String, usize> = HashMap::new();
    let mut misses: HashMap<String, usize> = HashMap::new();
    let mut zero = 0;
    let mut score_sum = 0.0;
    let mut scored = 0;
    for row in rows {
        if let Some(query) = row.get("query").and_then(|v| v.as_str()) {
            unique.insert(query.to_string());
        }
        let top1 = row.get("top1").and_then(|v| v.as_str());
        let results = row.get("results").and_then(|v| v.as_u64());
        if top1.is_none() || results == Some(0) {
            zero += 1;
            if let Some(query) = row.get("query").and_then(|v| v.as_str()) {
                *misses.entry(query.to_string()).or_default() += 1;
            }
        }
        if let Some(id) = top1 {
            *picks.entry(id.to_string()).or_default() += 1;
        }
        if let Some(score) = row.get("top1_score").and_then(|v| v.as_f64()) {
            score_sum += score;
            scored += 1;
        }
    }
    let mut top1: Vec<(String, usize)> = picks.into_iter().collect();
    top1.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut misses: Vec<(String, usize)> = misses.into_iter().collect();
    misses.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    StatsSummary {
        queries: rows.len(),
        unique: unique.len(),
        zero,
        scored,
        avg_top1_score: if scored == 0 {
            None
        } else {
            Some(score_sum / scored as f64)
        },
        top1,
        misses,
    }
}

#[derive(Debug, PartialEq)]
struct JudgeSummary {
    total: usize,
    applied: usize,
    fallback: usize,
    contradiction: usize,
    latencies: Vec<u64>,
}

impl JudgeSummary {
    fn median_latency(&self) -> Option<u64> {
        if self.latencies.is_empty() {
            return None;
        }
        let mut v = self.latencies.clone();
        v.sort_unstable();
        Some(v[v.len() / 2])
    }
}

fn summarize_judge(rows: &[serde_json::Value]) -> JudgeSummary {
    let mut s = JudgeSummary {
        total: rows.len(),
        applied: 0,
        fallback: 0,
        contradiction: 0,
        latencies: Vec::new(),
    };
    for row in rows {
        let applied = row.get("applied").and_then(serde_json::Value::as_bool).unwrap_or(false);
        if applied {
            s.applied += 1;
        } else {
            s.fallback += 1;
        }
        // A contradiction only counts where the judge actually produced verdicts.
        if applied && row.get("contradiction").and_then(serde_json::Value::as_bool) == Some(true) {
            s.contradiction += 1;
        }
        if let Some(ms) = row.get("latency_ms").and_then(serde_json::Value::as_u64) {
            s.latencies.push(ms);
        }
    }
    s
}

/// One miss: a query that returned nothing, or returned only weak matches.
#[derive(Debug, PartialEq)]
struct Miss {
    query: String,
    count: usize,
    kind: &'static str,
    top1: Option<String>,
    top1_score: Option<f64>,
    /// Written before `event_id`/`command` existed.
    legacy: bool,
}

/// Below this top score a result is kept but not trusted.
const LOW_SCORE: f64 = 5.0;

fn classify_misses(rows: &[serde_json::Value]) -> Vec<Miss> {
    type MissKey = (String, &'static str);
    type MissAcc = (usize, Option<String>, Option<f64>, bool);
    let mut by_key: HashMap<MissKey, MissAcc> = HashMap::new();
    for row in rows {
        let Some(query) = row.get("query").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let top1 = row.get("top1").and_then(serde_json::Value::as_str).map(str::to_string);
        // Rows written before `results` existed still load; fall back to top1.
        let results = row.get("results").and_then(serde_json::Value::as_u64);
        let score = row.get("top1_score").and_then(serde_json::Value::as_f64);
        // Korean rows are historical: the catalog is English, so they cannot
        // measure search quality. Kind takes precedence over zero/low.
        let kind = if contains_hangul(query) {
            "non-english"
        } else if results == Some(0) || top1.is_none() {
            "zero-result"
        } else if score.map(|s| s < LOW_SCORE).unwrap_or(false) {
            "low-score"
        } else {
            continue;
        };
        let legacy = row.get("event_id").is_none() || row.get("command").is_none();
        let entry = by_key
            .entry((query.to_string(), kind))
            .or_insert((0, None, None, legacy));
        entry.0 += 1;
        entry.1 = top1;
        entry.2 = score;
        // Latest row wins, matching the log's append-only latest-wins rule.
        entry.3 = legacy;
    }
    let mut out: Vec<Miss> = by_key
        .into_iter()
        .map(|((query, kind), (count, top1, top1_score, legacy))| Miss {
            query,
            count,
            kind,
            top1,
            top1_score,
            legacy,
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.query.cmp(&b.query)));
    out
}

fn run_misses(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(args, &["--json", "--limit", "--all"], &["--limit"], false) {
        eprintln!("byeol misses: {e}");
        return ExitCode::from(2);
    }
    let all = args.iter().any(|a| a == "--all");
    let limit = match value_of(args, "--limit") {
        None => 20,
        Some(v) => match v.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => {
                eprintln!("byeol misses: invalid --limit \"{v}\"");
                return ExitCode::from(2);
            }
        },
    };
    let rows = read_jsonl(&data_dir().join("queries.jsonl"));
    let classified = classify_misses(&rows);
    let hidden_non_english = classified.iter().filter(|m| m.kind == "non-english").count();
    let misses: Vec<&Miss> = classified
        .iter()
        .filter(|m| all || m.kind != "non-english")
        .collect();

    if args.iter().any(|a| a == "--json") {
        let payload = json!({
            "runs": rows.len(),
            "misses": misses.iter().take(limit).map(|m| json!({
                "query": m.query,
                "kind": m.kind,
                "count": m.count,
                "top1": m.top1,
                "top1_score": m.top1_score,
                "legacy": m.legacy,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return ExitCode::SUCCESS;
    }

    let zero = misses.iter().filter(|m| m.kind == "zero-result").count();
    let low = misses.iter().filter(|m| m.kind == "low-score").count();
    println!("runs: {}", rows.len());
    println!("zero-result: {zero}");
    println!("low-score (top1 < {LOW_SCORE}): {low}");
    if all {
        let non_english = misses.iter().filter(|m| m.kind == "non-english").count();
        println!("non-english: {non_english}");
    } else if hidden_non_english > 0 {
        println!("non-english: {hidden_non_english} hidden (use --all)");
    }
    if misses.is_empty() {
        return ExitCode::SUCCESS;
    }
    println!();
    for m in misses.iter().take(limit) {
        let line = match (m.kind, &m.top1, m.top1_score) {
            ("zero-result", _, _) => format!("  [zero]  {}  (x{})", m.query, m.count),
            ("non-english", _, _) => format!("  [non-en] {}  (x{})", m.query, m.count),
            (_, Some(id), Some(score)) => {
                format!("  [low]   {}  (x{})  top1={id} {score}", m.query, m.count)
            }
            _ => format!("  [low]   {}  (x{})", m.query, m.count),
        };
        if m.legacy {
            println!("{line}  (legacy)");
        } else {
            println!("{line}");
        }
    }
    ExitCode::SUCCESS
}

fn run_stats(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(args, &["--json"], &[], false) {
        eprintln!("byeol stats: {e}");
        return ExitCode::from(2);
    }
    let path = data_dir().join("queries.jsonl");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let rows: Vec<serde_json::Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();

    let s = summarize(&rows);
    let loads = summarize_loads(&read_jsonl(&data_dir().join("loads.jsonl")));
    let zero_rate = if rows.is_empty() {
        0.0
    } else {
        s.zero as f64 / rows.len() as f64 * 100.0
    };

    if args.iter().any(|a| a == "--json") {
        let payload = json!({
            "path": path.display().to_string(),
            "queries": s.queries,
            "unique": s.unique,
            "zero": s.zero,
            "zeroRate": zero_rate,
            "avgTop1Score": s.avg_top1_score.map(round_score),
            "top1": s.top1.iter().take(20)
                .map(|(id, n)| json!({"id": id, "count": n}))
                .collect::<Vec<_>>(),
            "misses": s.misses.iter().take(20)
                .map(|(query, n)| json!({"query": query, "count": n}))
                .collect::<Vec<_>>(),
            "loads": {
                "total": loads.total,
            },
            "recent": rows.iter().rev().take(10).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return ExitCode::SUCCESS;
    }

    println!(
        "log: {} ({} queries, {} unique, {:.1}% no match)",
        path.display(),
        s.queries,
        s.unique,
        zero_rate
    );
    println!("loads: {}", loads.total);

    let judge = summarize_judge(&read_jsonl(&data_dir().join("judge.jsonl")));
    if judge.total > 0 {
        let pct = |n: usize, d: usize| if d == 0 { 0.0 } else { 100.0 * n as f64 / d as f64 };
        println!();
        println!("judge:");
        println!("  total:         {}", judge.total);
        println!("  applied:       {} ({:.1}%)", judge.applied, pct(judge.applied, judge.total));
        println!(
            "  fallback:      {} ({:.1}% of runs)",
            judge.fallback,
            pct(judge.fallback, judge.total)
        );
        println!(
            "  contradiction: {} ({:.1}% of applied)",
            judge.contradiction,
            pct(judge.contradiction, judge.applied)
        );
        match judge.median_latency() {
            Some(ms) => println!("  median latency: {ms}ms"),
            None => println!("  median latency: n/a"),
        }
    }
    if rows.is_empty() {
        return ExitCode::SUCCESS;
    }
    match s.avg_top1_score {
        Some(avg) => println!("avg top1 score: {avg:.1} (n={})", s.scored),
        None => println!("avg top1 score: n/a"),
    }
    println!("\ntop picks:");
    for (id, n) in s.top1.iter().take(10) {
        println!("  {n:>4}  {id}");
    }
    if !s.misses.is_empty() {
        println!("\nno match:");
        for (query, n) in s.misses.iter().take(10) {
            println!("  {n:>4}  {query}");
        }
    }
    println!("\nrecent:");
    for r in rows.iter().rev().take(5) {
        let q = r.get("query").and_then(|v| v.as_str()).unwrap_or("-");
        let id = r.get("top1").and_then(|v| v.as_str()).unwrap_or("no match");
        let score = r.get("top1_score").and_then(|v| v.as_f64());
        let results = r.get("results").and_then(|v| v.as_u64());
        match (score, results) {
            (Some(score), Some(results)) => {
                println!("  {q}  ->  {id}  ({score:.1}, {results} results)");
            }
            (Some(score), None) => println!("  {q}  ->  {id}  ({score:.1})"),
            _ => println!("  {q}  ->  {id}"),
        }
    }
    ExitCode::SUCCESS
}

const LABEL_ALLOWED: &[&str] = &[
    "--list",
    "--sample",
    "--stats",
    "--export",
    "--interactive",
    "--verdict",
    "--issue",
    "--skills",
    "--note",
    "--scope",
    "--limit",
    "--all",
    "--labeled",
    "--conflicts",
    "--json",
    "--seed",
    "--kind",
    "--include-eval",
    "--include-duplicates",
    "--out",
    "--command",
];

const LABEL_VALUED: &[&str] = label::VALUED_FLAGS;

fn run_label(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(args, LABEL_ALLOWED, LABEL_VALUED, true) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    let mode = match label::mode_from(args) {
        Ok(mode) => mode,
        Err(e) => {
            eprintln!("byeol label: {e}");
            return ExitCode::from(2);
        }
    };
    let positionals = positional_args(args, LABEL_VALUED);
    if matches!(mode, label::Mode::Rate) {
        if positionals.len() != 1 {
            eprintln!("byeol label: expected exactly one event id");
            return ExitCode::from(2);
        }
    } else if let Some(extra) = positionals.first() {
        eprintln!("byeol label: unexpected argument \"{extra}\"");
        return ExitCode::from(2);
    }
    match mode {
        label::Mode::List => cmd_label_list(args),
        label::Mode::Stats => cmd_label_stats(args),
        label::Mode::Rate => cmd_rate(args, &positionals[0]),
        label::Mode::Interactive => cmd_interactive(args),
        label::Mode::Sample(n) => cmd_sample(args, n),
        label::Mode::Export => cmd_export(args),
    }
}

/// Read both logs and bucket runs into groups.
fn label_groups() -> (Vec<label::Group>, Vec<label::Label>, usize, usize) {
    let dir = data_dir();
    let (events, invalid_lines) = label::read_events(&dir.join("queries.jsonl"));
    let (labels, invalid_labels) = label::read_labels(&dir.join("labels.jsonl"));
    let groups = label::group_events(events, &labels);
    (groups, labels, invalid_lines, invalid_labels)
}

fn label_state_name(state: &label::GroupState) -> &'static str {
    match state {
        label::GroupState::Unlabeled => "unlabeled",
        label::GroupState::Ready(_) => "ready",
        label::GroupState::Conflicted(_) => "conflicted",
    }
}

fn cmd_label_list(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &["--list", "--limit", "--all", "--labeled", "--conflicts", "--json"],
        &["--limit"],
        false,
    ) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    let limit = match value_of(args, "--limit") {
        None => 20,
        Some(value) => match value.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => {
                eprintln!("byeol label: invalid --limit \"{value}\" (expected a positive integer)");
                return ExitCode::from(2);
            }
        },
    };
    let conflicts = args.iter().any(|a| a == "--conflicts");
    let labeled = args.iter().any(|a| a == "--labeled");
    let all = args.iter().any(|a| a == "--all");
    let json_out = args.iter().any(|a| a == "--json");

    let (groups, _labels, _invalid_lines, _invalid_labels) = label_groups();
    let mut selected: Vec<&label::Group> = groups
        .iter()
        .filter(|group| {
            if conflicts {
                matches!(group.state, label::GroupState::Conflicted(_))
            } else {
                match group.state {
                    label::GroupState::Unlabeled => true,
                    label::GroupState::Ready(_) => labeled,
                    label::GroupState::Conflicted(_) => false,
                }
            }
        })
        .filter(|group| all || !contains_hangul(&group.query_norm))
        .collect();
    selected.truncate(limit);

    if json_out {
        let payload = json!({
            "groups": selected
                .iter()
                .map(|group| {
                    let last = group.events.last();
                    json!({
                        "query_key": group.query_key,
                        "query_norm": group.query_norm,
                        "query": last.map(|e| e.query.clone()).unwrap_or_default(),
                        "command": last.map(|e| e.command.clone()).unwrap_or_default(),
                        "event_id": last.map(|e| e.event_id.clone()).unwrap_or_default(),
                        "top5": last.map(|e| e.top5.clone()).unwrap_or_default(),
                        "runs": group.events.len(),
                        "state": label_state_name(&group.state),
                    })
                })
                .collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return ExitCode::SUCCESS;
    }

    if selected.is_empty() {
        println!("no groups");
        return ExitCode::SUCCESS;
    }
    for group in selected {
        let last = group.events.last();
        let query = last.map(|e| e.query.as_str()).unwrap_or_default();
        let event_id = last.map(|e| e.event_id.as_str()).unwrap_or_default();
        let top5 = last.map(|e| e.top5.join(",")).unwrap_or_default();
        println!(
            "{:<10} {:>3}  {}  {}  {}  top5={}",
            label_state_name(&group.state),
            group.events.len(),
            query,
            event_id,
            group.query_key,
            top5
        );
    }
    ExitCode::SUCCESS
}

fn cmd_label_stats(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(args, &["--stats", "--json"], &[], false) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    let (groups, labels, invalid_lines, invalid_labels) = label_groups();
    let stats = label::summarize(&groups, &labels, invalid_lines, invalid_labels);

    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&stats).unwrap());
        return ExitCode::SUCCESS;
    }

    println!("groups: {}", stats.groups);
    println!("ready: {}", stats.ready);
    println!("unlabeled: {}", stats.unlabeled);
    println!("conflicted: {}", stats.conflicted);
    println!("invalid_lines: {}", stats.invalid_lines);
    println!("invalid_labels: {}", stats.invalid_labels);
    println!("orphan_labels: {}", stats.orphan_labels);
    for (verdict, n) in &stats.by_verdict {
        println!("verdict {verdict}: {n}");
    }
    for (issue, n) in &stats.by_issue {
        println!("issue {issue}: {n}");
    }
    for (command, verdicts) in &stats.by_command {
        for (verdict, n) in verdicts {
            println!("command {command} verdict {verdict}: {n}");
        }
    }
    ExitCode::SUCCESS
}

/// First free sibling of `path`, numbering `-2`, `-3`, … before the extension.
///
/// A path without an extension gets a bare `-2` suffix (not a `.json` added on);
/// one with an extension keeps `{stem}-{n}.{ext}`.
fn free_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let mut n = 2;
    loop {
        let candidate = match path.extension() {
            Some(_) => {
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("labels");
                let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("json");
                parent.join(format!("{stem}-{n}.{ext}"))
            }
            None => {
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("labels");
                parent.join(format!("{name}-{n}"))
            }
        };
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Write ready `find` labels as an eval case file.
fn cmd_export(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &["--export", "--out", "--command", "--include-duplicates"],
        &["--out", "--command"],
        false,
    ) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    let command = value_of(args, "--command").unwrap_or("find");
    if let Err(e) = label::check_export_command(command) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    let (groups, _labels, _invalid_lines, _invalid_labels) = label_groups();
    let (cases, conflicted) = label::export_cases(&groups);
    let include_duplicates = args.iter().any(|a| a == "--include-duplicates");
    let (cases, skipped) = if include_duplicates {
        (cases, 0)
    } else {
        label::dedupe_against_eval(cases, &eval_query_norms())
    };

    let out = match value_of(args, "--out") {
        Some(path) => PathBuf::from(path),
        None => {
            let stamp = label::utc_rfc3339(now_secs());
            PathBuf::from(format!("eval/labels-{}.json", &stamp[..10]))
        }
    };
    let out = free_path(&out);

    let text = match serde_json::to_string_pretty(&cases) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("byeol label: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        eprintln!("byeol label: {}: {e}", parent.display());
        return ExitCode::from(2);
    }
    if let Err(e) = std::fs::write(&out, format!("{text}\n")) {
        eprintln!("byeol label: {}: {e}", out.display());
        return ExitCode::from(2);
    }
    println!("{}", out.display());
    println!("note: update eval/LABELS.md when adding this set.");
    if !conflicted.is_empty() {
        eprintln!(
            "skipped {} conflicted group(s): {}",
            conflicted.len(),
            conflicted.join(", ")
        );
    }
    if skipped > 0 {
        eprintln!("skipped duplicates: {skipped}");
    }
    ExitCode::SUCCESS
}

/// Split `--skills` on commas, trim, drop empties, and dedupe in order.
fn parse_skills(raw: &str) -> Vec<String> {
    let mut skills: Vec<String> = Vec::new();
    for part in raw.split(',') {
        let skill = part.trim();
        if skill.is_empty() || skills.iter().any(|s| s == skill) {
            continue;
        }
        skills.push(skill.to_string());
    }
    skills
}

fn cmd_rate(args: &[String], event_id: &str) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &["--verdict", "--issue", "--skills", "--note", "--scope"],
        &["--verdict", "--issue", "--skills", "--note", "--scope"],
        true,
    ) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    let Some(raw_verdict) = value_of(args, "--verdict") else {
        eprintln!("byeol label: missing --verdict");
        return ExitCode::from(2);
    };
    let Some(verdict) = label::parse_verdict(raw_verdict) else {
        eprintln!("byeol label: unknown verdict \"{raw_verdict}\"");
        return ExitCode::from(2);
    };
    let issue = value_of(args, "--issue");
    let skills = parse_skills(value_of(args, "--skills").unwrap_or(""));
    let note = value_of(args, "--note").unwrap_or("");
    let scope = value_of(args, "--scope").unwrap_or("event");

    let dir = data_dir();
    let (events, _invalid_lines) = label::read_events(&dir.join("queries.jsonl"));
    let label = match label::label_for_event(
        &events,
        event_id,
        verdict,
        issue,
        &skills,
        note,
        scope,
    ) {
        Ok(label) => label,
        Err(e) => {
            eprintln!("byeol label: {e}");
            return ExitCode::from(2);
        }
    };

    if std::env::var("BYEOLJARI_NO_LOG").is_ok() {
        println!("BYEOLJARI_NO_LOG set; not writing {}", label.label_id);
        return ExitCode::SUCCESS;
    }
    if let Err(e) = label::append_label(&dir.join("labels.jsonl"), &label) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    println!("{}", label.label_id);
    ExitCode::SUCCESS
}

/// Print a prompt and read one trimmed line. `None` means EOF or a read error.
fn prompt_line(stdin: &std::io::Stdin, prompt: &str) -> Option<String> {
    use std::io::Write;
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    match stdin.read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim().to_string()),
    }
}

fn cmd_interactive(args: &[String]) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &["--interactive", "--limit", "--all"],
        &["--limit"],
        false,
    ) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    if !std::io::stdin().is_terminal() {
        eprintln!("byeol label: --interactive needs a terminal");
        return ExitCode::from(2);
    }
    let limit = match value_of(args, "--limit") {
        None => 20,
        Some(value) => match value.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => {
                eprintln!("byeol label: invalid --limit \"{value}\" (expected a positive integer)");
                return ExitCode::from(2);
            }
        },
    };
    let all = args.iter().any(|a| a == "--all");

    let dir = data_dir();
    let (events, _invalid_lines) = label::read_events(&dir.join("queries.jsonl"));
    let (labels, _invalid_labels) = label::read_labels(&dir.join("labels.jsonl"));
    let groups = label::group_events(events.clone(), &labels);
    let selected: Vec<&label::Group> = groups
        .iter()
        .filter(|group| matches!(group.state, label::GroupState::Unlabeled))
        .filter(|group| all || !contains_hangul(&group.query_norm))
        .take(limit)
        .collect();

    if selected.is_empty() {
        println!("no groups");
        return ExitCode::SUCCESS;
    }

    let stdin = std::io::stdin();
    let mut labeled = 0;
    for group in selected {
        let Some(event) = group.events.last() else {
            continue;
        };
        println!();
        println!("query: {}", event.query);
        if event.top5.is_empty() {
            println!("top5: (none)");
        } else {
            println!("top5: {}", event.top5.join(", "));
        }

        let mut stop = false;
        loop {
            let Some(input) = prompt_line(&stdin, "verdict [g/b/u/a/?/q]> ") else {
                stop = true;
                break;
            };
            if input == "q" {
                stop = true;
                break;
            }
            let Some(verdict) = label::parse_verdict(&input) else {
                println!("unknown verdict \"{input}\"");
                continue;
            };

            // Prompt skills for good/bad only, re-asking just this sub-question
            // until it is answered, so a blank list does not rewind the verdict.
            let mut skills = Vec::new();
            if matches!(verdict, "good" | "bad") {
                loop {
                    let Some(raw) = prompt_line(&stdin, "expected skills (comma list)> ") else {
                        stop = true;
                        break;
                    };
                    skills = parse_skills(&raw);
                    if skills.is_empty() {
                        println!("verdict \"{verdict}\" needs at least one expected skill");
                        continue;
                    }
                    break;
                }
                if stop {
                    break;
                }
            }

            // bad prompts its issue; the other verdicts carry an implied issue.
            let mut issue = None;
            if verdict == "bad" {
                loop {
                    let prompt = "issue [r=retrieval_failure/k=ranking_failure]> ";
                    let Some(raw) = prompt_line(&stdin, prompt) else {
                        stop = true;
                        break;
                    };
                    match raw.as_str() {
                        "r" => {
                            issue = Some("retrieval_failure");
                            break;
                        }
                        "k" => {
                            issue = Some("ranking_failure");
                            break;
                        }
                        other => println!("unknown issue \"{other}\""),
                    }
                }
                if stop {
                    break;
                }
            } else {
                issue = implied_issue(verdict);
            }

            match label::label_for_event(
                &events,
                &event.event_id,
                verdict,
                issue,
                &skills,
                "",
                "event",
            ) {
                Ok(label) => {
                    if std::env::var("BYEOLJARI_NO_LOG").is_ok() {
                        println!("BYEOLJARI_NO_LOG set; not writing {}", label.label_id);
                    } else if let Err(e) = label::append_label(&dir.join("labels.jsonl"), &label) {
                        eprintln!("byeol label: {e}");
                        return ExitCode::from(2);
                    } else {
                        println!("{}", label.label_id);
                    }
                    labeled += 1;
                    break;
                }
                Err(e) => {
                    println!("{e}");
                    continue;
                }
            }
        }
        if stop {
            break;
        }
    }
    println!("labeled {labeled}");
    ExitCode::SUCCESS
}

/// The issue a verdict implies, for the `unanswerable`/`ambiguous` shortcuts
/// that never prompt for one. `good`/`uncertain` carry none; `bad` is prompted.
fn implied_issue(verdict: &str) -> Option<&'static str> {
    match verdict {
        "unanswerable" => Some("catalog_gap"),
        "ambiguous" => Some("ambiguous_query"),
        _ => None,
    }
}

/// Kind of a group, read off its last run the same way `--interactive` does.
fn group_kind(group: &label::Group) -> &'static str {
    if contains_hangul(&group.query_norm) {
        return "non-english";
    }
    let Some(event) = group.events.last() else {
        return "zero-result";
    };
    if event.results == 0 || event.top1.is_none() {
        "zero-result"
    } else if event.top1_score.is_some_and(|score| score < LOW_SCORE) {
        "low-score"
    } else {
        "success"
    }
}

/// Map `--kind` to one kind, or `None` when the flag is absent (all three).
fn parse_kind_filter(value: Option<&str>) -> Result<Option<&'static str>, String> {
    match value {
        None => Ok(None),
        Some("success") => Ok(Some("success")),
        Some("zero-result") => Ok(Some("zero-result")),
        Some("low-score") => Ok(Some("low-score")),
        Some(other) => Err(format!(
            "unknown --kind \"{other}\" (expected success, zero-result, or low-score)"
        )),
    }
}

/// Normalized queries from one eval case file; empty when it cannot be parsed.
fn norms_from_json(text: &str) -> Vec<String> {
    let Ok(cases) = serde_json::from_str::<Vec<eval::Case>>(text) else {
        return Vec::new();
    };
    cases
        .iter()
        .map(|case| label::normalize_query(&case.query))
        .collect()
}

/// Normalized queries in the top-level `dir/*.json` case files.
///
/// Committed sets live next to the binary (`eval/live-*.json`), so export has to
/// look at the working tree too; missing files or non-case JSON are ignored.
fn eval_query_norms_in(dir: &Path) -> HashSet<String> {
    let mut norms = HashSet::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return norms;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") || !path.is_file() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        norms.extend(norms_from_json(&text));
    }
    norms
}

/// Normalized queries already covered by embedded sets or `eval/*.json`.
fn eval_query_norms() -> HashSet<String> {
    let mut norms = HashSet::new();
    for set in EVAL_SETS {
        let Some(text) = eval_text(set) else {
            continue;
        };
        norms.extend(norms_from_json(text));
    }
    norms.extend(eval_query_norms_in(Path::new("eval")));
    norms
}

fn cmd_sample(args: &[String], n: usize) -> ExitCode {
    if let Err(e) = validate_args(
        args,
        &["--sample", "--seed", "--kind", "--include-eval", "--all", "--json"],
        &["--sample", "--seed", "--kind"],
        false,
    ) {
        eprintln!("byeol label: {e}");
        return ExitCode::from(2);
    }
    let json_out = args.iter().any(|a| a == "--json");
    let include_eval = args.iter().any(|a| a == "--include-eval");
    let all = args.iter().any(|a| a == "--all");
    let kind_filter = match parse_kind_filter(value_of(args, "--kind")) {
        Ok(kind) => kind,
        Err(e) => {
            eprintln!("byeol label: {e}");
            return ExitCode::from(2);
        }
    };
    let seed = match value_of(args, "--seed") {
        None => now_secs(),
        Some(value) => match value.parse::<u64>() {
            Ok(seed) => seed,
            Err(_) => {
                eprintln!("byeol label: invalid --seed \"{value}\" (expected an unsigned integer)");
                return ExitCode::from(2);
            }
        },
    };

    let (groups, _labels, _invalid_lines, _invalid_labels) = label_groups();
    let mut candidates: Vec<&label::Group> = groups
        .iter()
        .filter(|group| matches!(group.state, label::GroupState::Unlabeled))
        .filter(|group| kind_filter.is_none_or(|kind| group_kind(group) == kind))
        .filter(|group| all || !contains_hangul(&group.query_norm))
        .collect();
    candidates.sort_by(|a, b| {
        a.query_key
            .cmp(&b.query_key)
            .then_with(|| a.query_norm.cmp(&b.query_norm))
    });

    let pairs: Vec<(String, String)> = candidates
        .iter()
        .map(|group| (group.query_key.clone(), group.query_norm.clone()))
        .collect();
    let pairs = if include_eval {
        pairs
    } else {
        label::retain_not_in(pairs, &eval_query_norms())
    };
    let by_key: HashMap<(&str, &str), &label::Group> = candidates
        .iter()
        .map(|group| ((group.query_key.as_str(), group.query_norm.as_str()), *group))
        .collect();
    let picked: Vec<&label::Group> = pairs
        .iter()
        .map(|(key, norm)| by_key[&(key.as_str(), norm.as_str())])
        .collect();

    let chosen = label::sample_indices(picked.len(), n, seed);

    if json_out {
        let rows: Vec<serde_json::Value> = chosen
            .iter()
            .map(|&i| {
                let group = picked[i];
                let last = group.events.last();
                json!({
                    "query_key": group.query_key,
                    "query_norm": group.query_norm,
                    "query": last.map(|e| e.query.clone()).unwrap_or_default(),
                    "command": last.map(|e| e.command.clone()).unwrap_or_default(),
                    "event_id": last.map(|e| e.event_id.clone()).unwrap_or_default(),
                    "top5": last.map(|e| e.top5.clone()).unwrap_or_default(),
                    "kind": group_kind(group),
                })
            })
            .collect();
        let payload = json!({ "seed": seed, "groups": rows });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return ExitCode::SUCCESS;
    }

    println!("seed: {seed}");
    if chosen.is_empty() {
        println!("no candidates");
        return ExitCode::SUCCESS;
    }
    for &i in &chosen {
        let group = picked[i];
        let last = group.events.last();
        let query = last.map(|e| e.query.as_str()).unwrap_or_default();
        let event_id = last.map(|e| e.event_id.as_str()).unwrap_or_default();
        let top5 = last.map(|e| e.top5.join(",")).unwrap_or_default();
        println!(
            "  [{}] {}  {}  top5={}  ({} runs)",
            group_kind(group),
            query,
            event_id,
            top5,
            group.events.len()
        );
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_broken_pipe_matches_std_epipe_payloads() {
        let stdout: Box<dyn std::any::Any + Send> =
            Box::new("failed printing to stdout: Broken pipe (os error 32)".to_string());
        let stderr: Box<dyn std::any::Any + Send> =
            Box::new("failed printing to stderr: Broken pipe (os error 32)".to_string());
        assert!(is_broken_pipe(stdout.as_ref()));
        assert!(is_broken_pipe(stderr.as_ref()));
    }

    #[test]
    fn is_broken_pipe_ignores_other_panics() {
        let magic: Box<dyn std::any::Any + Send> = Box::new("real bug");
        let owned: Box<dyn std::any::Any + Send> = Box::new("real bug".to_string());
        let unrelated: Box<dyn std::any::Any + Send> =
            Box::new("failed printing to stdout: Input/output error");
        assert!(!is_broken_pipe(magic.as_ref()));
        assert!(!is_broken_pipe(owned.as_ref()));
        assert!(!is_broken_pipe(unrelated.as_ref()));
    }

    #[test]
    fn root_flags_are_repeatable() {
        let args = vec![
            "--root".to_string(),
            "/a".to_string(),
            "--root".to_string(),
            "/b".to_string(),
        ];
        assert_eq!(
            roots_from(&args),
            vec![PathBuf::from("/a"), PathBuf::from("/b")]
        );
    }

    #[test]
    fn validate_args_rejects_unknown_and_valueless_options() {
        assert!(validate_args(&["--nope".into()], &["--json"], &[], true).is_err());
        assert!(validate_args(&["--limit".into()], &["--limit"], &["--limit"], true).is_err());
        assert!(validate_args(
            &["--limit".into(), "--json".into()],
            &["--limit", "--json"],
            &["--limit"],
            true
        )
        .is_err());
        assert!(validate_args(
            &["--root".into(), "/tmp".into()],
            &["--root"],
            &["--root"],
            true
        )
        .is_ok());
    }

    #[test]
    fn validate_args_respects_positionals() {
        assert!(validate_args(&["query".into()], &[], &[], true).is_ok());
        assert!(validate_args(&["query".into()], &[], &[], false).is_err());
    }

    #[test]
    fn eval_rejects_set_and_file_together() {
        let args = vec![
            "--set".to_string(),
            "dev-en".to_string(),
            "--file".to_string(),
            "x.json".to_string(),
        ];
        assert!(validate_args(&args, &["--set", "--file"], &["--set", "--file"], false).is_ok());
        assert!(eval_source_conflict(&args));
        assert!(!eval_source_conflict(&["--set".into(), "dev-en".into()]));
    }

    #[test]
    fn eval_rejects_force_without_save() {
        let args = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<String>>();
        assert_eq!(
            force_requires_save(&args(&["--force"])),
            Err("--force requires --save".to_string())
        );
        assert!(force_requires_save(&args(&["--save", "r.json", "--force"])).is_ok());
        assert!(force_requires_save(&args(&["--save", "r.json"])).is_ok());
        assert!(force_requires_save(&args(&[])).is_ok());
    }

    #[test]
    fn parse_skills_trims_drops_empty_and_dedupes() {
        assert_eq!(
            parse_skills(" a, b , ,a,c,b "),
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );
        assert!(parse_skills("").is_empty());
        assert!(parse_skills(" , ").is_empty());
    }

    #[test]
    fn label_rejects_unknown_options() {
        assert!(validate_args(&["--nope".into()], &["--list"], &[], true).is_err());
        assert!(validate_args(&["--nope".into()], LABEL_ALLOWED, LABEL_VALUED, true).is_err());
        assert!(validate_args(&["--list".into()], LABEL_ALLOWED, LABEL_VALUED, true).is_ok());
    }

    #[test]
    fn label_accepts_export_include_duplicates_flag() {
        assert!(
            validate_args(
                &["--export".into(), "--include-duplicates".into()],
                LABEL_ALLOWED,
                LABEL_VALUED,
                true
            )
            .is_ok()
        );
    }

    #[test]
    fn positional_args_counts_positionals_and_skips_valued() {
        assert_eq!(
            positional_args(&["q-1-2".into(), "extra".into()], &[]),
            vec!["q-1-2".to_string(), "extra".to_string()]
        );
        assert!(
            positional_args(&["--verdict".into(), "good".into()], &["--verdict"]).is_empty()
        );
        assert_eq!(
            positional_args(
                &["--list".into(), "--limit".into(), "3".into()],
                &["--limit"]
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn implied_issue_maps_the_non_prompted_verdicts() {
        assert_eq!(implied_issue("unanswerable"), Some("catalog_gap"));
        assert_eq!(implied_issue("ambiguous"), Some("ambiguous_query"));
        assert_eq!(implied_issue("good"), None);
        assert_eq!(implied_issue("bad"), None);
        assert_eq!(implied_issue("uncertain"), None);
    }

    #[test]
    fn free_path_numbers_without_adding_dot_json_to_extensionless_paths() {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("byeoljari-free-{n}"));
        std::fs::create_dir_all(&dir).unwrap();

        let bare = dir.join("out");
        std::fs::write(&bare, "x").unwrap();
        assert_eq!(free_path(&bare), dir.join("out-2"));

        let with_ext = dir.join("labels.json");
        std::fs::write(&with_ext, "x").unwrap();
        assert_eq!(free_path(&with_ext), dir.join("labels-2.json"));

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parse_kind_filter_accepts_known_kinds_only() {
        assert_eq!(parse_kind_filter(None), Ok(None));
        assert_eq!(parse_kind_filter(Some("success")), Ok(Some("success")));
        assert_eq!(parse_kind_filter(Some("zero-result")), Ok(Some("zero-result")));
        assert_eq!(parse_kind_filter(Some("low-score")), Ok(Some("low-score")));
        let err = parse_kind_filter(Some("bogus")).unwrap_err();
        assert!(err.contains("bogus"), "{err}");
        assert!(err.contains("zero-result"), "lists valid kinds: {err}");
    }

    #[test]
    fn limit_defaults_and_requires_positive_integer() {
        assert_eq!(limit_from(&[]).unwrap(), 5);
        assert_eq!(limit_from(&["--limit".into(), "3".into()]).unwrap(), 3);
        assert!(limit_from(&["--limit".into(), "abc".into()]).is_err());
        assert!(limit_from(&["--limit".into(), "0".into()]).is_err());
    }

    #[test]
    fn unmanaged_sources_skip_managed_roots() {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let home = std::env::temp_dir().join(format!("byeoljari-unmanaged-{n}"));
        let managed = home.join(".cache/opencode/npm");
        std::fs::create_dir_all(managed.join("p/skills/x")).unwrap();
        std::fs::write(
            managed.join("p/skills/x/SKILL.md"),
            "---\nname: x\ndescription: x\n---\n",
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".hermes/skills/y")).unwrap();
        std::fs::write(
            home.join(".hermes/skills/y/SKILL.md"),
            "---\nname: y\ndescription: y\n---\n",
        )
        .unwrap();

        let out = unmanaged_sources(&home, &[managed.clone()]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].path, home.join(".hermes/skills"));
        assert_eq!(out[0].count, 1);
        assert!(!out[0].ephemeral);

        let all = unmanaged_sources(&home, &[]);
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|u| u.ephemeral && u.count == 1));

        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn every_eval_set_has_embedded_data() {
        assert_eq!(EVAL_SETS.len(), 10);
        for set in EVAL_SETS {
            assert!(eval_text(set).is_some(), "missing {set}");
        }
        assert!(eval_text("nope").is_none());
    }

    #[test]
    fn norms_from_json_normalizes_and_tolerates_bad_input() {
        let text = r#"[{"query":"Review  JWT","expect":["a"]},{"query":"New   Query","expect":[]}]"#;
        assert_eq!(norms_from_json(text), vec!["review jwt", "new query"]);
        assert!(norms_from_json("not json").is_empty());
        assert!(norms_from_json(r#"[{"query":"no expect"}]"#).is_empty());
    }

    #[test]
    fn eval_query_norms_in_reads_top_level_json_only() {
        let dir = std::env::temp_dir().join(format!("byeol-norms-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(
            dir.join("set.json"),
            r#"[{"query":"Review  JWT","expect":["a"]}]"#,
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "Review  JWT").unwrap();
        std::fs::write(
            dir.join("nested").join("deep.json"),
            r#"[{"query":"Nested","expect":[]}]"#,
        )
        .unwrap();

        let norms = eval_query_norms_in(&dir);
        assert!(norms.contains("review jwt"));
        assert_eq!(norms.len(), 1, "non-JSON and nested files are skipped");
        assert!(eval_query_norms_in(&dir.join("missing")).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }


    #[test]
    fn save_report_refuses_overwrite_without_force() {
        let dir = std::env::temp_dir().join(format!("byeol-report-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.json");
        save_report(&path, false, "{}\n").unwrap();
        assert!(save_report(&path, false, "{\"x\":1}\n").is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{}\n",
            "refused save leaves the old report intact"
        );
        save_report(&path, true, "{\"x\":1}\n").unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"x\""));
        assert!(!dir.join(format!("r.json.tmp-{}", std::process::id())).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn log_entry_records_results_and_scores() {
        let pairs = vec![
            ("alpha".to_string(), 12.345),
            ("beta".to_string(), 6.789),
        ];
        let entry = log_entry("query", &pairs, "find", 42);
        assert_eq!(entry["ts"], json!(42));
        assert_eq!(entry["query"], json!("query"));
        assert_eq!(entry["results"], json!(2));
        assert_eq!(entry["top1"], json!("alpha"));
        assert_eq!(entry["top5"], json!(["alpha", "beta"]));
        assert_eq!(entry["top1_score"].as_f64(), Some(12.35));
        assert_eq!(entry["scores"], json!([12.35, 6.79]));
        assert_eq!(entry["command"], json!("find"));
        assert_eq!(entry["query_norm"], json!("query"));
    }

    #[test]
    fn log_entry_records_grouping_fields() {
        let entry = log_entry("Review  JWT", &[("a".to_string(), 1.0)], "find", 42);
        assert_eq!(entry["query_norm"], json!("review jwt"));
        assert_eq!(
            entry["query_key"],
            json!(format!("find:{:016x}", label::fnv1a64("review jwt")))
        );
        assert!(entry["event_id"].as_str().unwrap().starts_with("q-"));
    }

    #[test]
    fn log_entry_records_an_empty_result_with_the_command() {
        let entry = log_entry("nothing", &[], "recommend", 7);
        assert_eq!(entry["command"], json!("recommend"));
        assert_eq!(entry["results"], json!(0));
        assert_eq!(entry["top1"], json!(null));
        assert_eq!(entry["top5"], json!([]));
        assert!(entry["event_id"].as_str().unwrap().starts_with("q-"));
        assert_eq!(entry["query_norm"], json!("nothing"));
        assert_eq!(
            entry["query_key"],
            json!(format!("recommend:{:016x}", label::fnv1a64("nothing")))
        );
    }

    #[test]
    fn summarize_judge_uses_the_right_denominators() {
        let rows = vec![
            json!({"applied": true, "contradiction": true, "latency_ms": 900}),
            json!({"applied": true, "contradiction": false, "latency_ms": 950}),
            json!({"applied": false, "latency_ms": 12}),
        ];
        let s = summarize_judge(&rows);
        assert_eq!(s.total, 3);
        assert_eq!(s.applied, 2);
        assert_eq!(s.fallback, 1);
        assert_eq!(s.contradiction, 1, "only applied runs can contradict");
        assert_eq!(s.median_latency(), Some(900));
    }

    #[test]
    fn classify_misses_splits_zero_and_low_score() {
        let rows = vec![
            json!({"query": "nothing", "results": 0, "top1": null}),
            json!({"query": "weak", "results": 3, "top1": "a", "top1_score": 2.5}),
            json!({"query": "fine", "results": 3, "top1": "b", "top1_score": 20.0}),
        ];
        let misses = classify_misses(&rows);
        assert_eq!(misses.len(), 2);
        assert!(misses.iter().any(|m| m.query == "nothing" && m.kind == "zero-result"));
        assert!(misses.iter().any(|m| m.query == "weak" && m.kind == "low-score"));
        assert!(!misses.iter().any(|m| m.query == "fine"));
    }

    #[test]
    fn classify_misses_separates_non_english_and_legacy() {
        let rows = vec![
            json!({"query":"다크모드 색이 이상해요","results":0,"top1":null}),
            json!({"query":"x","results":0,"top1":null}),
            json!({"query":"x","results":0,"top1":null,"event_id":"q-1-2","command":"find"}),
        ];
        let misses = classify_misses(&rows);
        assert!(misses.iter().any(|m| m.query == "다크모드 색이 이상해요" && m.kind == "non-english"));
        let x_legacy = misses.iter().find(|m| m.query == "x").unwrap();
        assert_eq!(x_legacy.kind, "zero-result");
        // 마지막 `x` 행이 id를 가지므로 합쳐진 항목은 legacy가 아니다.
        assert!(!x_legacy.legacy);
    }

    #[test]
    fn classify_misses_keeps_old_rows_without_results_field() {
        // Pre-0.4 lines have no `results`; a top1 means it was not a miss.
        let rows = vec![json!({"query": "old", "top1": "a", "top1_score": 20.0})];
        assert!(classify_misses(&rows).is_empty());
    }

    #[test]
    fn summarize_counts_zero_results_and_average_score() {
        let rows = vec![
            json!({"query":"a","top1":"x","results":1,"top1_score":10.0}),
            json!({"query":"a","top1":null,"results":0}),
            json!({"query":"b","top1":"y","top1_score":20}),
            json!({"query":"c"}),
        ];
        let s = summarize(&rows);
        assert_eq!(s.queries, 4);
        assert_eq!(s.unique, 3);
        assert_eq!(s.zero, 2);
        assert_eq!(s.scored, 2);
        assert_eq!(s.avg_top1_score, Some(15.0));
        assert_eq!(s.top1, vec![("x".to_string(), 1), ("y".to_string(), 1)]);
        assert_eq!(
            s.misses,
            vec![("a".to_string(), 1), ("c".to_string(), 1)]
        );
    }

    #[test]
    fn summarize_groups_repeated_misses() {
        let rows = vec![
            json!({"query":"missing","top1":null,"results":0}),
            json!({"query":"missing","top1":null,"results":0}),
            json!({"query":"found","top1":"x","results":1}),
        ];
        let s = summarize(&rows);
        assert_eq!(s.zero, 2);
        assert_eq!(s.misses, vec![("missing".to_string(), 2)]);
    }

    #[test]
    fn status_json_matches_catalog_hash() {
        let root = std::env::temp_dir().join(format!("byeol-status-{}", std::process::id()));
        std::fs::create_dir_all(root.join("alpha")).unwrap();
        std::fs::write(
            root.join("alpha").join("SKILL.md"),
            "---\nname: Alpha\ndescription: alpha skill\n---\nbody\n",
        )
        .unwrap();
        let skills = search::load_skills(std::slice::from_ref(&root));
        let c = catalog::info(&skills);
        let payload = status_payload(1, 1, 0, 1, &c.hash, &[], &[]);
        assert_eq!(payload["catalog_hash"], c.hash);
        assert_eq!(payload["skills"], 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
