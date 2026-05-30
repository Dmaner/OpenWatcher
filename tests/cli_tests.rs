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

        let config_content = fs::read_to_string(project_path.join("watcher.toml")).unwrap();
        assert!(config_content.contains("myproject"));
        assert!(config_content.contains("schema_version"));
    }

    #[test]
    fn test_init_rejects_empty_name() {
        let mut cmd = Command::cargo_bin("watcher").unwrap();
        cmd.arg("init")
            .arg("")
            .assert()
            .failure();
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
        cmd.current_dir(dir.path())
            .arg("run")
            .assert()
            .failure();
    }
}
