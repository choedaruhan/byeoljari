//! Skill roots declared in OpenCode config files (`opencode.json[c]`).
//!
//! OpenCode lets a config declare extra local skill directories in `skills`.
//! Those entries are the highest-precedence source, so they are appended after
//! the directory-based roots in [`crate::search::default_roots`]. Only local
//! paths are honored: `http://`/`https://` entries and the retired `urls` key
//! are dropped without any network access.
//!
//! Config discovery follows OpenCode: the global config, then project configs
//! from the filesystem root to the current directory (direct files first, then
//! files inside `.opencode/`). A malformed or unreadable file is skipped and
//! reported through the caller-provided sink; the default `append_roots` wrapper
//! prints it as one stderr warning, and it never fails the command.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWarning {
    pub file: PathBuf,
    pub reason: String,
}

impl std::fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "byeol: ignoring skill config {}: {}",
            self.file.display(),
            self.reason
        )
    }
}

/// Appends config-declared skill roots to `roots`.
///
/// `roots` already holds the directory-based sources, and `ancestors` lists the
/// project directories from the filesystem root to the current directory. An
/// entry is only added when it resolves to an existing directory that is not the
/// same directory as one already present, so existing roots keep their position
/// and display path.
// Kept stderr-default wrapper per the approved plan; no in-repo caller remains.
#[allow(dead_code)]
pub fn append_roots(roots: &mut Vec<PathBuf>, home: &Path, ancestors: &[PathBuf]) {
    append_roots_with(roots, home, ancestors, &mut |w| eprintln!("{w}"));
}

/// Like [`append_roots`], but reports each unreadable or malformed config to
/// `warn` instead of printing to stderr.
pub fn append_roots_with(
    roots: &mut Vec<PathBuf>,
    home: &Path,
    ancestors: &[PathBuf],
    warn: &mut dyn FnMut(ConfigWarning),
) {
    // The last ancestor *is* the cwd, so the caller's view of it is used instead
    // of asking the process again.
    let cwd = ancestors.last().cloned().unwrap_or_default();
    for file in config_files(home, ancestors) {
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) => {
                warn(ConfigWarning {
                    file,
                    reason: e.to_string(),
                });
                continue;
            }
        };
        let value = match parse_jsonc(&text) {
            Ok(value) => value,
            Err(e) => {
                warn(ConfigWarning {
                    file,
                    reason: e.to_string(),
                });
                continue;
            }
        };
        for declared in skill_paths(&value) {
            if declared.is_empty() {
                continue;
            }
            let candidate = resolve(&declared, home, &cwd);
            if !candidate.is_dir() {
                continue;
            }
            if roots
                .iter()
                .any(|existing| same_dir(existing, &candidate, &cwd))
            {
                continue;
            }
            roots.push(candidate);
        }
    }
}

/// Config files in OpenCode priority order, low to high.
fn config_files(home: &Path, ancestors: &[PathBuf]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if path.is_file() && !files.contains(&path) {
            files.push(path);
        }
    };

    let global = home.join(".config").join("opencode");
    push(global.join("opencode.json"));
    push(global.join("opencode.jsonc"));

    for ancestor in ancestors {
        push(ancestor.join("opencode.json"));
        push(ancestor.join("opencode.jsonc"));
    }
    // Every `.opencode` config overrides every direct config.
    for ancestor in ancestors {
        push(ancestor.join(".opencode").join("opencode.json"));
        push(ancestor.join(".opencode").join("opencode.jsonc"));
    }
    files
}

/// Extracts local skill paths from a parsed config value.
///
/// `skills` is either an array of paths or the retired object form
/// `{ "paths": [...] }`. The `urls` key is ignored, and URL entries are dropped.
fn skill_paths(value: &Value) -> Vec<String> {
    let Some(skills) = value.get("skills") else {
        return Vec::new();
    };
    let items = match skills {
        Value::Array(items) => items,
        Value::Object(map) => match map.get("paths") {
            Some(Value::Array(items)) => items,
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .filter(|entry| !is_url(entry))
        .map(str::to_string)
        .collect()
}

fn is_url(entry: &str) -> bool {
    entry
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || entry
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

/// Expands `~`, makes the path absolute (relative paths are cwd-relative), and
/// removes `.`/`..` without touching the filesystem.
fn resolve(declared: &str, home: &Path, cwd: &Path) -> PathBuf {
    let path = if declared == "~" {
        home.to_path_buf()
    } else if let Some(rest) = declared.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(declared)
    };
    absolute_lexical(&path, cwd)
}

fn absolute_lexical(path: &Path, cwd: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    lexical_normalize(&absolute)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                match out.components().next_back() {
                    // `/..` is `/`; a leading `..` of a relative path is dropped
                    // only because every caller has already made the path absolute.
                    Some(Component::RootDir) | Some(Component::Prefix(_)) | None => {}
                    _ => {
                        out.pop();
                    }
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// True when both paths name the same directory. Symlinks are compared by their
/// canonical form; when that fails, lexically normalized absolute paths decide.
fn same_dir(a: &Path, b: &Path, cwd: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    absolute_lexical(a, cwd) == absolute_lexical(b, cwd)
}

fn parse_jsonc(text: &str) -> Result<Value, serde_json::Error> {
    serde_json::from_str(&strip_jsonc(text))
}

/// Rewrites JSONC into JSON: drops comments and trailing commas while copying
/// string contents byte for byte. Newlines inside comments are preserved so
/// serde's line numbers still point at the original file.
///
/// A UTF-8 BOM is removed, but only at the very start of the file: U+FEFF is no
/// longer Unicode whitespace, so leaving it in place made serde reject the whole
/// config. BOMs elsewhere are passed through untouched.
fn strip_jsonc(input: &str) -> String {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    let mut pending_comma = false;

    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }

        match c {
            '"' => {
                flush_comma(&mut out, &mut pending_comma);
                in_string = true;
                out.push('"');
            }
            // Hold the comma until the next value character: before `}` or `]`
            // it is a trailing comma and gets dropped.
            ',' => pending_comma = true,
            '}' | ']' => {
                pending_comma = false;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                while let Some(&next) = chars.peek() {
                    if next == '\n' || next == '\r' {
                        break;
                    }
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                    }
                    if star && next == '/' {
                        break;
                    }
                    star = next == '*';
                }
            }
            c if c.is_whitespace() => out.push(c),
            _ => {
                flush_comma(&mut out, &mut pending_comma);
                out.push(c);
            }
        }
    }
    out
}

fn flush_comma(out: &mut String, pending: &mut bool) {
    if *pending {
        out.push(',');
        *pending = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skills_of(text: &str) -> Vec<String> {
        skill_paths(&parse_jsonc(text).expect("valid JSONC"))
    }

    #[test]
    fn schema_url_survives_comment_stripping() {
        let text = r#"{
  "$schema": "https://opencode.ai/config.json",
  "skills": ["./team-skills"],
}"#;
        assert_eq!(skills_of(text), vec!["./team-skills"]);
    }

    #[test]
    fn comment_markers_inside_strings_are_preserved() {
        let text = r#"{"skills": ["./a//b", "./c/*d*/e", "https://example.com/x"]}"#;
        assert_eq!(skills_of(text), vec!["./a//b", "./c/*d*/e"]);
    }

    #[test]
    fn escaped_quote_does_not_end_the_string() {
        let text = r#"{"skills": ["./say\"//hi"]}"#;
        assert_eq!(skills_of(text), vec!["./say\"//hi"]);
    }

    #[test]
    fn trailing_commas_are_removed() {
        let text = r#"{
  "skills": ["./a", "./b",],
}"#;
        assert_eq!(skills_of(text), vec!["./a", "./b"]);
    }

    #[test]
    fn comment_between_comma_and_closer_is_removed() {
        let text = r#"{"skills": ["./a", /* keep */ ]}"#;
        assert_eq!(skills_of(text), vec!["./a"]);
    }

    #[test]
    fn unterminated_constructs_never_panic() {
        let unterminated_string = r#"{"skills": ["./a"#;
        assert!(parse_jsonc(unterminated_string).is_err());

        let unterminated_comment = r#"{"skills": "nope"} /* never closed"#;
        assert!(parse_jsonc(unterminated_comment).is_ok());

        let dangling_comma = r#"{"skills": ["./a", "#;
        assert!(parse_jsonc(dangling_comma).is_err());
    }

    #[test]
    fn object_form_uses_paths_and_ignores_urls() {
        let text = r#"{
  "skills": {
    "paths": ["./legacy-skills", "https://example.com/catalog/"],
    "urls": ["https://example.com/catalog/"]
  }
}"#;
        assert_eq!(skills_of(text), vec!["./legacy-skills"]);
    }

    #[test]
    fn non_string_and_missing_shapes_are_ignored() {
        assert!(skills_of(r#"{"skills": 3}"#).is_empty());
        assert!(skills_of(r#"{"skills": {"paths": "x", "urls": []}}"#).is_empty());
        assert!(skills_of(r#"{"skills": [1, null, true]}"#).is_empty());
        assert!(skills_of(r#"{"other": []}"#).is_empty());
    }

    #[test]
    fn leading_bom_does_not_hide_the_declared_roots() {
        let text = "\u{feff}{\"skills\": [\"./team-skills\"]}";
        assert_eq!(skills_of(text), vec!["./team-skills"]);
    }

    #[test]
    fn relative_paths_resolve_against_the_given_cwd_and_are_normalized() {
        let home = Path::new("/home/test");
        // A cwd the process is not in: resolution must use the caller's view, not
        // `std::env::current_dir()`.
        let cwd = Path::new("/fake/project/nested");
        assert_eq!(
            resolve("./team-skills", home, cwd),
            PathBuf::from("/fake/project/nested/team-skills")
        );
        assert_eq!(
            resolve("team-skills/../team-skills", home, cwd),
            PathBuf::from("/fake/project/nested/team-skills")
        );
        assert_eq!(
            resolve("~/global-skills", home, cwd),
            home.join("global-skills")
        );
        assert_eq!(resolve("~", home, cwd), home);
        assert_eq!(
            resolve("/opt/skills/../skills", home, cwd),
            PathBuf::from("/opt/skills")
        );
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "byeoljari-config-{tag}-{}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn malformed_and_unreadable_configs_warn_through_injected_sink() {
        let root = temp_dir("warn");
        let home = root.join("home");
        let project = root.join("project");
        let global = home.join(".config").join("opencode").join("opencode.json");
        let malformed = project.join("opencode.jsonc");
        fs::create_dir_all(global.parent().unwrap()).unwrap();
        fs::create_dir_all(project.join("team-skills")).unwrap();
        // Invalid UTF-8 makes `read_to_string` fail (unreadable config).
        fs::write(&global, [0xff, 0xfe, 0x00]).unwrap();
        fs::write(
            &malformed,
            r#"{"skills": ["./team-skills", /* never closed"#,
        )
        .unwrap();

        let mut roots = Vec::new();
        let mut warnings = Vec::new();
        append_roots_with(
            &mut roots,
            &home,
            std::slice::from_ref(&project),
            &mut |w| warnings.push(w),
        );

        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].file, global);
        assert_eq!(warnings[1].file, malformed);
        for warning in &warnings {
            assert!(!warning.reason.is_empty(), "{warning:?}");
            let prefix = format!(
                "byeol: ignoring skill config {}: ",
                warning.file.display()
            );
            assert!(warning.to_string().starts_with(&prefix), "{warning}");
        }
        assert!(roots.is_empty(), "{roots:?}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn valid_config_adds_roots_without_warnings() {
        let root = temp_dir("valid");
        let home = root.join("home");
        let project = root.join("project");
        let team_skills = project.join("team-skills");
        fs::create_dir_all(&team_skills).unwrap();
        fs::write(
            project.join("opencode.jsonc"),
            r#"{"skills": ["./team-skills"]}"#,
        )
        .unwrap();

        let mut roots = Vec::new();
        let mut warnings = Vec::new();
        append_roots_with(
            &mut roots,
            &home,
            std::slice::from_ref(&project),
            &mut |w| warnings.push(w),
        );

        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(roots, vec![team_skills]);
        fs::remove_dir_all(root).unwrap();
    }
}
