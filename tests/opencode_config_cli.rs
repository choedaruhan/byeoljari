//! End-to-end coverage for skill roots declared in OpenCode `opencode.json[c]`.
//!
//! Every test drives the real binary inside a temp fixture with an isolated
//! `HOME`, `XDG_DATA_HOME`, and working directory, so ambient configs and skill
//! roots cannot leak into the assertions.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// Owns a temp directory and removes it even when an assertion panics.
struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before UNIX epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "byeol-opencode-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("home")).expect("create home dir");
        std::fs::create_dir_all(dir.join("data")).expect("create data dir");
        // Resolve symlinks (`/var` -> `/private/var`) so expected paths match the
        // absolute paths a process resolves its working directory to.
        let dir = std::fs::canonicalize(&dir).expect("canonicalize fixture");
        Self { dir }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(&path, content).expect("write fixture file");
        path
    }

    fn write_skill(&self, root_rel: &str, id: &str, name: &str, description: &str) -> PathBuf {
        self.write(
            &format!("{root_rel}/{id}/SKILL.md"),
            &format!("---\nname: {name}\ndescription: {description}\n---\n\nBody for {id}.\n"),
        )
    }

    /// Runs the real binary with the fixture as `HOME` and an isolated cwd.
    fn run(&self, cwd: &str, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_byeol"));
        cmd.args(args)
            .current_dir(self.path(cwd))
            .env("HOME", self.path("home"))
            .env("XDG_DATA_HOME", self.path("data"))
            .env("BYEOLJARI_NO_LOG", "1")
            .env("BYEOLJARI_NO_ALIASES", "1")
            .env_remove("BYEOLJARI_SKILLS")
            .env_remove("BYEOLJARI_ALIASES");
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
        cmd.output().expect("run byeol")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn stdout_json(output: &Output) -> Value {
    let text = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("stdout is not JSON ({e}):\n{text}"))
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn status_roots(output: &Output) -> Vec<String> {
    stdout_json(output)["roots"]
        .as_array()
        .expect("roots array")
        .iter()
        .map(|root| root["path"].as_str().expect("root path string").to_string())
        .collect()
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

const SCHEMA: &str = r#""$schema": "https://opencode.ai/config.json","#;

#[test]
fn ac1_project_config_jsonc_contributes_a_root_skill() {
    let fx = Fixture::new("ac1");
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  // team skills live in the repo
  "skills": ["./team-skills"],
}}"#
        ),
    );
    fx.write_skill(
        "project/team-skills",
        "orbit-widget",
        "Orbit Widget",
        "Build and style orbit widgets for dashboards.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    let payload = stdout_json(&status);
    assert_eq!(payload["skills"], 1);
    assert!(payload.get("warnings").is_none(), "{payload}");
    let team = display(&fx.path("project/team-skills"));
    assert!(status_roots(&status).contains(&team), "{payload}");

    let find = fx.run("project", &["find", "orbit widget", "--json"], &[]);
    assert_eq!(find.status.code(), Some(0), "{}", stderr_text(&find));
    assert_eq!(stdout_json(&find)["results"][0]["id"], "orbit-widget");

    let load = fx.run("project", &["load", "orbit-widget"], &[]);
    assert_eq!(load.status.code(), Some(0), "{}", stderr_text(&load));
    let body = String::from_utf8_lossy(&load.stdout);
    assert!(body.contains("Body for orbit-widget."), "{body}");
}

#[test]
fn ac2_legacy_object_form_ignores_urls_without_network() {
    let fx = Fixture::new("ac2");
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": {{
    "paths": ["./legacy-skills"],
    "urls": ["https://example.com/catalog/"]
  }}
}}"#
        ),
    );
    fx.write_skill(
        "project/legacy-skills",
        "legacy-skill",
        "Legacy Skill",
        "Old object-form skill root.",
    );

    let started = Instant::now();
    let status = fx.run("project", &["status", "--json"], &[]);
    let elapsed = started.elapsed();
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    assert!(elapsed.as_secs() < 2, "took {elapsed:?}");

    let payload = stdout_json(&status);
    assert_eq!(payload["skills"], 1);
    let roots = status_roots(&status);
    assert!(roots.contains(&display(&fx.path("project/legacy-skills"))));
    assert!(roots.iter().all(|root| !root.contains("http")), "{roots:?}");
}

#[test]
fn ac3_url_entries_are_skipped_but_local_paths_are_kept() {
    let fx = Fixture::new("ac3");
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["https://example.com/skills/", "./local-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "project/local-skills",
        "local-skill",
        "Local Skill",
        "A local skill next to a URL entry.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    let payload = stdout_json(&status);
    assert_eq!(payload["skills"], 1);
    assert!(status_roots(&status).contains(&display(&fx.path("project/local-skills"))));
    assert!(
        status_roots(&status)
            .iter()
            .all(|root| !root.contains("http"))
    );
}

#[test]
fn ac4_broken_config_warns_once_and_never_fails_the_command() {
    let fx = Fixture::new("ac4");
    let config = fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./team-skills",
  /* never closed
"#
        ),
    );
    fx.write_skill(
        "project/team-skills",
        "broken-config-skill",
        "Broken Config Skill",
        "Should not be discovered.",
    );
    // A directory-based root keeps `status` from reaching the "no roots" exit
    // path, so the assertion is about the broken config, not an empty library.
    fx.write_skill(
        "project/.claude/skills",
        "baseline-skill",
        "Baseline Skill",
        "Available without any config.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    let payload = stdout_json(&status);
    let stderr = stderr_text(&status);
    assert!(stderr.contains("ignoring skill config"), "{stderr}");
    assert_eq!(stderr.matches(&display(&config)).count(), 1, "{stderr}");
    let warnings = payload["warnings"].as_array().expect("warnings array");
    assert_eq!(warnings.len(), 1, "{payload}");
    let warning = warnings[0].as_str().expect("warning string");
    assert!(warning.contains("byeol: ignoring skill config"), "{warning}");
    assert!(warning.contains(&display(&config)), "{warning}");
    assert_eq!(warning, stderr.trim_end());
    assert_eq!(payload["skills"], 1, "{payload}");
    assert!(
        !status_roots(&status).contains(&display(&fx.path("project/team-skills"))),
        "{payload}"
    );

    let find = fx.run("project", &["find", "x", "--json"], &[]);
    assert_eq!(find.status.code(), Some(0), "{}", stderr_text(&find));
    let find_payload = stdout_json(&find);
    assert!(find_payload.get("warnings").is_none(), "{find_payload}");
    let find_stderr = stderr_text(&find);
    assert_eq!(
        find_stderr.matches("ignoring skill config").count(),
        1,
        "{find_stderr}"
    );
}

#[test]
fn ac5_byeoljari_skills_env_replaces_discovery_and_config() {
    let fx = Fixture::new("ac5");
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./team-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "project/team-skills",
        "config-only",
        "Config Only",
        "Must stay invisible under BYEOLJARI_SKILLS.",
    );
    fx.write_skill(
        "env-skills",
        "env-skill",
        "Env Skill",
        "Visible through the environment override.",
    );
    let env_root = display(&fx.path("env-skills"));

    let status = fx.run(
        "project",
        &["status", "--json"],
        &[("BYEOLJARI_SKILLS", &env_root)],
    );
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    let payload = stdout_json(&status);
    assert_eq!(payload["skills"], 1, "{payload}");
    assert_eq!(status_roots(&status), vec![env_root]);
    assert!(stderr_text(&status).is_empty(), "{}", stderr_text(&status));
}

#[test]
fn ac6_relative_paths_resolve_against_cwd_not_the_config_directory() {
    let fx = Fixture::new("ac6");
    // The AC places this config in `nested/`, but ancestor discovery only reads
    // configs at or above the working directory, so `nested/opencode.jsonc`
    // can never be seen from `project`. Keeping the same entry one level up
    // preserves the contract under test: `./deep-skills` resolves against the
    // cwd, so `nested` must not find the sibling `project/deep-skills`.
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./deep-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "project/deep-skills",
        "deep-skill",
        "Deep Skill",
        "Lives next to the project config.",
    );
    fx.write_skill(
        "project/.claude/skills",
        "baseline-skill",
        "Baseline Skill",
        "Keeps `status` from exiting on an empty root set.",
    );
    std::fs::create_dir_all(fx.path("project/nested")).expect("create nested dir");
    let deep = display(&fx.path("project/deep-skills"));

    let from_project = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(
        from_project.status.code(),
        Some(0),
        "{}",
        stderr_text(&from_project)
    );
    assert!(status_roots(&from_project).contains(&deep));

    let from_nested = fx.run("project/nested", &["status", "--json"], &[]);
    assert_eq!(
        from_nested.status.code(),
        Some(0),
        "{}",
        stderr_text(&from_nested)
    );
    assert!(
        !status_roots(&from_nested).contains(&deep),
        "{:?}",
        status_roots(&from_nested)
    );
}

#[test]
fn ac7_empty_fixture_finds_no_roots_without_config_or_ambient_home() {
    let fx = Fixture::new("ac7");
    std::fs::create_dir_all(fx.path("project")).expect("create project");
    let status = fx.run("project", &["status"], &[]);
    assert_eq!(status.status.code(), Some(1));
    assert!(stderr_text(&status).contains("no skill roots found"));
}

#[test]
fn ac8_global_before_project_and_later_root_wins_duplicate_ids() {
    let fx = Fixture::new("ac8");
    fx.write(
        "home/.config/opencode/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["~/global-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "home/global-skills",
        "shared",
        "Global Shared",
        "Global definition of the shared skill.",
    );
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./project-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "project/project-skills",
        "shared",
        "Project Shared",
        "Project definition of the shared skill.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    let roots = status_roots(&status);
    let global = display(&fx.path("home/global-skills"));
    let project = display(&fx.path("project/project-skills"));
    assert_eq!(roots, vec![global, project]);

    let load = fx.run("project", &["load", "shared", "--json"], &[]);
    assert_eq!(load.status.code(), Some(0), "{}", stderr_text(&load));
    let payload = stdout_json(&load);
    assert_eq!(payload["name"], "Project Shared");
    assert_eq!(
        payload["base"].as_str().expect("base string"),
        display(&fx.path("project/project-skills/shared"))
    );
}

#[test]
fn ac9_duplicate_and_normalized_paths_appear_once() {
    let fx = Fixture::new("ac9");
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": [
    "./team-skills",
    "./team-skills",
    "team-skills/../team-skills",
    "./.opencode/skills"
  ]
}}"#
        ),
    );
    fx.write_skill(
        "project/team-skills",
        "team-skill",
        "Team Skill",
        "Declared repeatedly.",
    );
    fx.write_skill(
        "project/.opencode/skills",
        "opencode-skill",
        "OpenCode Skill",
        "Already a directory-based root.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    let roots = status_roots(&status);
    let team = display(&fx.path("project/team-skills"));
    let opencode = display(&fx.path("project/.opencode/skills"));
    assert_eq!(
        roots.iter().filter(|root| **root == team).count(),
        1,
        "{roots:?}"
    );
    assert_eq!(
        roots.iter().filter(|root| **root == opencode).count(),
        1,
        "{roots:?}"
    );
    assert!(
        roots
            .iter()
            .all(|root| !root.contains("team-skills/../team-skills")),
        "{roots:?}"
    );
    let opencode_at = roots.iter().position(|root| *root == opencode).unwrap();
    let team_at = roots.iter().position(|root| *root == team).unwrap();
    assert!(opencode_at < team_at, "{roots:?}");
}

#[test]
fn ac10_existing_root_order_is_unchanged_and_config_comes_last() {
    let fx = Fixture::new("ac10");
    fx.write_skill(
        "project/.claude/skills",
        "claude-skill",
        "Claude Skill",
        "Claude compatibility root.",
    );
    fx.write_skill(
        "project/.agents/skills",
        "agents-skill",
        "Agents Skill",
        "Agents compatibility root.",
    );
    fx.write_skill(
        "project/.opencode/skills",
        "opencode-skill",
        "OpenCode Skill",
        "OpenCode project root.",
    );
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./config-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "project/config-skills",
        "config-skill",
        "Config Skill",
        "Config-declared root, highest precedence.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    let expected = vec![
        display(&fx.path("project/.claude/skills")),
        display(&fx.path("project/.agents/skills")),
        display(&fx.path("project/.opencode/skills")),
        display(&fx.path("project/config-skills")),
    ];
    assert_eq!(status_roots(&status), expected);
    assert_eq!(stdout_json(&status)["skills"], 4);
}

#[test]
fn ac11_root_flag_bypasses_config_discovery() {
    let fx = Fixture::new("ac11");
    fx.write(
        "project/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./team-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "project/team-skills",
        "team-skill",
        "Team Skill",
        "Declared in config, bypassed by --root.",
    );
    fx.write_skill(
        "other-skills",
        "other-skill",
        "Other Skill",
        "Only source under --root.",
    );
    let other = display(&fx.path("other-skills"));

    let status = fx.run("project", &["status", "--json", "--root", &other], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    assert_eq!(status_roots(&status), vec![other]);
    assert_eq!(stdout_json(&status)["skills"], 1);
    assert!(stderr_text(&status).is_empty(), "{}", stderr_text(&status));
}

#[test]
fn bom_prefixed_config_still_contributes_its_roots() {
    let fx = Fixture::new("bom");
    fx.write(
        "project/opencode.jsonc",
        &format!("\u{feff}{{\n  {SCHEMA}\n  \"skills\": [\"./team-skills\"]\n}}"),
    );
    fx.write_skill(
        "project/team-skills",
        "bom-skill",
        "BOM Skill",
        "Declared in a config saved with a UTF-8 BOM.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    assert!(stderr_text(&status).is_empty(), "{}", stderr_text(&status));
    assert_eq!(stdout_json(&status)["skills"], 1);
    assert_eq!(
        status_roots(&status),
        vec![display(&fx.path("project/team-skills"))]
    );
}

#[test]
fn plain_json_configs_in_project_and_dot_opencode_are_read() {
    let fx = Fixture::new("plainjson");
    fx.write(
        "project/opencode.json",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./direct-json-skills"]
}}"#
        ),
    );
    fx.write(
        "project/.opencode/opencode.json",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./dot-json-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "project/direct-json-skills",
        "direct-json-skill",
        "Direct JSON Skill",
        "Declared in project/opencode.json.",
    );
    fx.write_skill(
        "project/dot-json-skills",
        "dot-json-skill",
        "Dot OpenCode JSON Skill",
        "Declared in project/.opencode/opencode.json.",
    );

    let status = fx.run("project", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    // Direct configs merge before `.opencode` configs, so the direct root is lower.
    assert_eq!(
        status_roots(&status),
        vec![
            display(&fx.path("project/direct-json-skills")),
            display(&fx.path("project/dot-json-skills")),
        ]
    );
    assert_eq!(stdout_json(&status)["skills"], 2);
}

#[test]
fn config_source_order_is_global_then_direct_then_dot_opencode_ancestors() {
    let fx = Fixture::new("order");
    fx.write(
        "home/.config/opencode/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["~/global-skills"]
}}"#
        ),
    );
    fx.write_skill(
        "home/global-skills",
        "global-skill",
        "Global Skill",
        "Global config root.",
    );
    // Farther ancestor: `proj`; closer ancestor: `proj/nest` (the cwd).
    fx.write(
        "proj/opencode.json",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./far-direct"]
}}"#
        ),
    );
    fx.write(
        "proj/nest/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./near-direct"]
}}"#
        ),
    );
    fx.write(
        "proj/.opencode/opencode.json",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./far-dot"]
}}"#
        ),
    );
    fx.write(
        "proj/nest/.opencode/opencode.jsonc",
        &format!(
            r#"{{
  {SCHEMA}
  "skills": ["./near-dot"]
}}"#
        ),
    );
    // Every relative entry resolves against the cwd, `proj/nest`.
    for (dir, id, name, description) in [
        (
            "far-direct",
            "far-direct-skill",
            "Far Direct",
            "Farther ancestor.",
        ),
        (
            "near-direct",
            "near-direct-skill",
            "Near Direct",
            "Closer ancestor.",
        ),
        (
            "far-dot",
            "far-dot-skill",
            "Far Dot",
            "Farther .opencode dir.",
        ),
        (
            "near-dot",
            "near-dot-skill",
            "Near Dot",
            "Closer .opencode dir.",
        ),
    ] {
        fx.write_skill(&format!("proj/nest/{dir}"), id, name, description);
    }

    let status = fx.run("proj/nest", &["status", "--json"], &[]);
    assert_eq!(status.status.code(), Some(0), "{}", stderr_text(&status));
    assert_eq!(
        status_roots(&status),
        vec![
            display(&fx.path("home/global-skills")),
            display(&fx.path("proj/nest/far-direct")),
            display(&fx.path("proj/nest/near-direct")),
            display(&fx.path("proj/nest/far-dot")),
            display(&fx.path("proj/nest/near-dot")),
        ]
    );
    assert_eq!(stdout_json(&status)["skills"], 5);
}
