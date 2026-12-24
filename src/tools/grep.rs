use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use serde_json::json;

use crate::error::{Error, Result};
use crate::llm::ToolDefinition;

pub fn definition() -> ToolDefinition {
    ToolDefinition {
        name: "grep".into(),
        description: "Search the contents of git-tracked files using ripgrep (rg). Returns matching lines with file paths and line numbers.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regex pattern to search for"
                },
                "glob": {
                    "type": "string",
                    "description": "Optional file glob to restrict search (e.g. '*.rs')"
                }
            },
            "required": ["pattern"]
        }),
    }
}

pub fn execute(repo_root: &Path, input: &serde_json::Value) -> Result<String> {
    let pattern = input["pattern"]
        .as_str()
        .ok_or_else(|| Error::Tool("grep: missing 'pattern' parameter".into()))?;

    let mut cmd = Command::new("rg");
    cmd.args([
        "--no-config",
        "--line-number",
        "--no-heading",
        "--max-count",
        "50",
        // Ends each path with a NUL, so it can be told apart from the match
        "--with-filename",
        "--null",
        "--path-separator=/",
    ])
    // `=` keeps a value that starts with `-` from being read as an rg option
    .arg(format!("--regexp={pattern}"))
    .current_dir(repo_root);

    if let Some(glob) = input.get("glob").and_then(|v| v.as_str()) {
        cmd.arg(format!("--glob={glob}"));
    }

    let output = cmd
        .output()
        .map_err(|e| Error::Tool(format!("grep: {e}")))?;

    // Exit code 2+ is an actual error; rg returns 1 for no matches
    if output.status.code().is_some_and(|c| c >= 2) {
        return Err(Error::Tool(format!(
            "grep: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }

    // rg also searches untracked files, and a glob overrides .gitignore. Keep to
    // what read_file permits: files tracked by git.
    let tracked = tracked_files(repo_root)?;
    let mut result = String::new();
    for line in output.stdout.split(|b| *b == b'\n') {
        let Some(nul) = line.iter().position(|b| *b == 0) else {
            continue;
        };
        let (path, rest) = (&line[..nul], &line[nul + 1..]);
        if tracked.contains(path) {
            result.push_str(&String::from_utf8_lossy(path));
            result.push(':');
            result.push_str(&String::from_utf8_lossy(rest));
            result.push('\n');
        }
    }

    if result.is_empty() {
        Ok("No matches found.".into())
    } else {
        Ok(result)
    }
}

fn tracked_files(repo_root: &Path) -> Result<HashSet<Vec<u8>>> {
    let output = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(repo_root)
        .output()
        .map_err(|e| Error::Tool(format!("grep: git ls-files: {e}")))?;
    if !output.status.success() {
        return Err(Error::Tool(format!(
            "grep: git ls-files: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(output
        .stdout
        .split(|b| *b == 0)
        .filter(|path| !path.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::TempRepo;
    use serde_json::json;

    #[test]
    fn test_grep_basic() {
        let repo = TempRepo::new();
        repo.write_file("hello.txt", "hello world\nfoo bar");
        repo.commit("init");

        let result = execute(repo.path(), &json!({"pattern": "hello"})).unwrap();
        assert!(
            result.contains("hello world"),
            "expected 'hello world' in: {result:?}"
        );
    }

    #[test]
    fn test_grep_no_matches() {
        let repo = TempRepo::new();
        repo.write_file("hello.txt", "hello world");
        repo.commit("init");

        let result = execute(repo.path(), &json!({"pattern": "zzzzz"})).unwrap();
        assert_eq!(result, "No matches found.");
    }

    #[test]
    fn test_grep_with_glob() {
        let repo = TempRepo::new();
        repo.write_file("a.rs", "fn main() {}");
        repo.write_file("b.txt", "fn main() {}");
        repo.commit("init");

        let result = execute(repo.path(), &json!({"pattern": "fn main", "glob": "*.rs"})).unwrap();
        assert!(result.contains("a.rs"), "expected 'a.rs' in: {result:?}");
        assert!(
            !result.contains("b.txt"),
            "unexpected 'b.txt' in: {result:?}"
        );
    }

    #[test]
    fn test_grep_missing_pattern() {
        let repo = TempRepo::new();
        let err = execute(repo.path(), &json!({})).unwrap_err();
        assert!(err.to_string().contains("missing 'pattern'"));
    }

    #[test]
    fn test_grep_output_format() {
        let repo = TempRepo::new();
        repo.write_file("src/a.rs", "one\ntwo");
        repo.commit("init");

        let result = execute(repo.path(), &json!({"pattern": "two"})).unwrap();
        assert_eq!(result, "src/a.rs:2:two\n");
    }

    #[test]
    fn test_grep_pattern_starting_with_dash() {
        let repo = TempRepo::new();
        repo.write_file("a.txt", "use --files here\nother");
        repo.commit("init");

        let result = execute(repo.path(), &json!({"pattern": "--files"})).unwrap();
        assert_eq!(result, "a.txt:1:use --files here\n");
    }

    #[test]
    fn test_grep_skips_untracked_files() {
        let repo = TempRepo::new();
        repo.write_file(".gitignore", ".env\n");
        repo.write_file("a.txt", "hello");
        repo.commit("init");
        repo.write_file(".env", "TOKEN=hello");
        repo.write_file("untracked.txt", "hello");

        let result = execute(repo.path(), &json!({"pattern": "hello"})).unwrap();
        assert_eq!(result, "a.txt:1:hello\n");

        let result = execute(repo.path(), &json!({"pattern": "hello", "glob": ".env"})).unwrap();
        assert_eq!(result, "No matches found.");
    }
}
