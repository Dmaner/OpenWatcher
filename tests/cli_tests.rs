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
        let home = dir.path().join("home");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.current_dir(dir.path())
            .arg("init")
            .arg("myproject")
            .env("HOME", &home)
            .assert()
            .success()
            .stdout(predicate::str::contains("cd myproject"))
            .stdout(predicate::str::contains(
                "watcher config set github-token <token>",
            ))
            .stdout(predicate::str::contains("watcher source add <github-url>"))
            .stdout(predicate::str::contains("watcher run"))
            .stdout(predicate::str::contains("watcher run myproject").not());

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
        assert!(project_path
            .join("templates/daily_report_reduce_prompt.md")
            .exists());

        let config_content = fs::read_to_string(project_path.join("watcher.toml")).unwrap();
        assert!(config_content.contains("myproject"));
        assert!(config_content.contains("schema_version"));
    }

    #[test]
    fn test_init_omits_token_step_when_global_token_exists() {
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");
        fs::create_dir_all(home.join(".watcher")).unwrap();
        fs::write(
            home.join(".watcher/config.toml"),
            r#"github_token = "already-configured"
"#,
        )
        .unwrap();
        let project_path = dir.path().join("sglang-omni");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        let output = cmd
            .current_dir(dir.path())
            .arg("init")
            .arg("sglang-omni")
            .env("HOME", &home)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let stdout = String::from_utf8(output).unwrap();

        assert!(stdout.contains("Initialized watcher project 'sglang-omni'"));
        assert!(project_path.exists());
        assert!(stdout.contains("cd sglang-omni"));
        assert!(!stdout.contains("watcher config set github-token <token>"));
        assert!(stdout.contains("watcher source add <github-url>"));
        assert!(stdout.contains("watcher run"));
        assert!(!stdout.contains("watcher run sglang-omni"));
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
    fn test_top_level_help_lists_all_commands() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("init"))
            .stdout(predicate::str::contains("config"))
            .stdout(predicate::str::contains("source"))
            .stdout(predicate::str::contains("run"))
            .stdout(predicate::str::contains("doctor"));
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
    fn test_run_help_includes_time() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("run")
            .arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("--time <DURATION>"))
            .stdout(predicate::str::contains("2d"));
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
    fn test_run_help_includes_notification_and_cron() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("run")
            .arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("--noti <PROVIDER>"))
            .stdout(predicate::str::contains("--cron <EXPR>"));
    }

    #[test]
    fn test_config_set_feishu_writes_global_config() {
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("config")
            .arg("set")
            .arg("feishu")
            .arg("--chat-id")
            .arg("oc_test")
            .arg("--as")
            .arg("bot")
            .env("HOME", &home)
            .assert()
            .success();

        let config = fs::read_to_string(home.join(".watcher/config.toml")).unwrap();
        assert!(config.contains("[notify.feishu]"));
        assert!(config.contains("chat_id = \"oc_test\""));
        assert!(config.contains("as = \"bot\""));
    }

    #[test]
    fn test_config_set_feishu_writes_user_id_target() {
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("config")
            .arg("set")
            .arg("feishu")
            .arg("--user-id")
            .arg("ou_test")
            .arg("--as")
            .arg("bot")
            .env("HOME", &home)
            .assert()
            .success();

        let config = fs::read_to_string(home.join(".watcher/config.toml")).unwrap();
        assert!(config.contains("[notify.feishu]"));
        assert!(config.contains("user_id = \"ou_test\""));
        assert!(!config.contains("chat_id ="));
        assert!(config.contains("as = \"bot\""));
    }

    #[test]
    fn test_config_set_feishu_rejects_missing_target() {
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("config")
            .arg("set")
            .arg("feishu")
            .arg("--as")
            .arg("bot")
            .env("HOME", &home)
            .assert()
            .failure()
            .stderr(predicate::str::contains("Set exactly one Feishu target"));
    }

    #[test]
    fn test_config_set_feishu_rejects_multiple_targets() {
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("config")
            .arg("set")
            .arg("feishu")
            .arg("--chat-id")
            .arg("oc_test")
            .arg("--user-id")
            .arg("ou_test")
            .arg("--as")
            .arg("bot")
            .env("HOME", &home)
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "--chat-id and --user-id cannot be used together",
            ));
    }

    #[test]
    fn test_config_set_feishu_rejects_invalid_identity() {
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");

        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("config")
            .arg("set")
            .arg("feishu")
            .arg("--chat-id")
            .arg("oc_test")
            .arg("--as")
            .arg("admin")
            .env("HOME", &home)
            .assert()
            .failure()
            .stderr(predicate::str::contains("Invalid Feishu identity"));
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
    fn test_run_rejects_notification_with_since() {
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
            .arg("--noti")
            .arg("feishu")
            .arg("--since")
            .arg("2026-05-01")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "--noti cannot be combined with --since",
            ));
    }

    #[test]
    fn test_run_rejects_cron_with_time() {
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
            .arg("--cron")
            .arg("0 0 * * *")
            .arg("--time")
            .arg("2d")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "--cron cannot be combined with --time",
            ));
    }

    #[test]
    fn test_run_rejects_invalid_notification_provider() {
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
            .arg("--noti")
            .arg("slack")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "Unsupported notification provider",
            ));
    }

    #[test]
    fn test_run_rejects_time_with_since() {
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
            .arg("--time")
            .arg("2d")
            .arg("--since")
            .arg("2026-05-01")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "--time cannot be combined with --since",
            ));
    }

    #[test]
    fn test_run_rejects_time_with_reset_today() {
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
            .arg("--time")
            .arg("2d")
            .arg("--reset-today")
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "--time cannot be combined with --reset-today",
            ));
    }

    #[test]
    fn test_run_rejects_invalid_time_duration() {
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
            .arg("--time")
            .arg("2x")
            .assert()
            .failure()
            .stderr(predicate::str::contains("Invalid --time value"));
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
