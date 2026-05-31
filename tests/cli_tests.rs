#[cfg(test)]
mod tests {
    use assert_cmd::Command;
    use predicates::prelude::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_init_creates_project_structure() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("myproject");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .success();

        assert!(project_path.exists());
        assert!(project_path.join("watcher.toml").exists());
        assert!(project_path.join("sources").exists());
        assert!(project_path.join("reports").exists());
        assert!(project_path.join("templates/system_prompt.md").exists());
        assert!(project_path
            .join("templates/item_summary_prompt.md")
            .exists());
        assert!(project_path
            .join("templates/translation_prompt.zh.md")
            .exists());

        let config_content = fs::read_to_string(project_path.join("watcher.toml")).unwrap();
        assert!(config_content.contains("myproject"));
        assert!(config_content.contains("schema_version"));
    }

    #[test]
    fn test_init_rejects_empty_name() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init").arg("").assert().failure();
    }

    #[test]
    fn test_init_rejects_existing_directory() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("existing");
        fs::create_dir(&project_path).unwrap();

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .failure();
    }

    #[test]
    fn test_source_add_invalid_url() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("testproj");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .success();

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.current_dir(&project_path)
            .arg("source")
            .arg("add")
            .arg("not-a-valid-url")
            .assert()
            .failure();
    }

    #[test]
    fn test_cli_version() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("--version")
            .assert()
            .success()
            .stdout(predicate::str::contains("watcher"));
    }

    #[test]
    fn test_run_fails_outside_project() {
        let dir = TempDir::new().unwrap();
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.current_dir(dir.path()).arg("run").assert().failure();
    }

    #[test]
    fn test_run_help_includes_reset_today() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("run")
            .arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("--reset-today"));
    }

    #[test]
    fn test_run_help_includes_zh_and_not_language() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        let output = cmd
            .arg("run")
            .arg("--help")
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let help = String::from_utf8(output).unwrap();

        assert!(help.contains("--zh"));
        assert!(!help.contains("--language"));
    }

    #[test]
    fn test_run_rejects_reset_today_with_since() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("testproj");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .success();

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.current_dir(&project_path)
            .arg("run")
            .arg("--reset-today")
            .arg("--since")
            .arg("2026-05-01")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "--reset-today cannot be combined with --since",
            ));
    }

    #[test]
    fn test_init_rejects_path_traversal() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init").arg("../escape").assert().failure();
    }

    #[test]
    fn test_init_rejects_shell_metacharacters() {
        let metachars = ["a;b", "a&&b", "a|b", "a$b", "a`b"];
        for name in &metachars {
            let mut cmd = Command::cargo_bin("watcher").unwrap();
            cmd.arg("init").arg(name).assert().failure();
        }
    }

    #[test]
    fn test_source_rejects_hostile_host_with_github_in_path() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("testproj");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .success();

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.current_dir(&project_path)
            .arg("source")
            .arg("add")
            .arg("https://evil.test/path/github.com/owner/repo")
            .assert()
            .failure();
    }

    #[test]
    fn test_source_rejects_query_and_fragment() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("testproj2");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .success();

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.current_dir(&project_path)
            .arg("source")
            .arg("add")
            .arg("https://github.com/owner/repo?tab=issues")
            .assert()
            .failure();
    }

    #[test]
    fn test_source_rejects_extra_path_segments() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("testproj");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .success();

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.current_dir(&project_path)
            .arg("source")
            .arg("add")
            .arg("https://github.com/owner/repo/settings")
            .assert()
            .failure();
    }

    #[test]
    fn test_init_accepts_absolute_path() {
        let dir = TempDir::new().unwrap();
        let project_path = dir.path().join("escape-test");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg(project_path.display().to_string())
            .assert()
            .success();

        assert!(project_path.exists());
        assert!(project_path.join("watcher.toml").exists());
    }
}
