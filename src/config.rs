use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::models::{GlobalConfig, ProjectConfig, SourceConfig, SourceState, WatcherError};

pub fn global_config_dir() -> PathBuf {
    dirs_home().join(".watcher")
}

pub fn global_config_path() -> PathBuf {
    global_config_dir().join("config.toml")
}

fn dirs_home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

pub fn read_global_config() -> Result<GlobalConfig, WatcherError> {
    let path = global_config_path();
    if !path.exists() {
        return Ok(GlobalConfig {
            github_token: None,
            huggingface_token: None,
            llm: None,
            notify: None,
        });
    }
    let content = fs::read_to_string(&path).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to read global config {}: {}",
            path.display(),
            e
        ))
    })?;
    toml::from_str(&content).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to parse global config {}: {}",
            path.display(),
            e
        ))
    })
}

pub fn write_global_config(config: &GlobalConfig) -> Result<(), WatcherError> {
    let dir = global_config_dir();
    fs::create_dir_all(&dir).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to create config directory {}: {}",
            dir.display(),
            e
        ))
    })?;
    let path = global_config_path();
    let content = toml::to_string_pretty(config)
        .map_err(|e| WatcherError::Config(format!("Failed to serialize global config: {}", e)))?;
    atomic_write(&path, &content)?;
    set_file_permissions(&path)?;
    Ok(())
}

pub fn update_global_config<F>(updater: F) -> Result<(), WatcherError>
where
    F: FnOnce(&mut GlobalConfig),
{
    let path = global_config_path();
    let mut config = if path.exists() {
        read_global_config()?
    } else {
        GlobalConfig {
            github_token: None,
            huggingface_token: None,
            llm: None,
            notify: None,
        }
    };
    updater(&mut config);
    write_global_config(&config)
}

pub fn read_project_config(project_path: &Path) -> Result<ProjectConfig, WatcherError> {
    let path = project_path.join("watcher.toml");
    let content = fs::read_to_string(&path).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to read project config {}: {}",
            path.display(),
            e
        ))
    })?;
    toml::from_str(&content).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to parse project config {}: {}",
            path.display(),
            e
        ))
    })
}

pub fn write_project_config(
    project_path: &Path,
    config: &ProjectConfig,
) -> Result<(), WatcherError> {
    let path = project_path.join("watcher.toml");
    let content = toml::to_string_pretty(config)
        .map_err(|e| WatcherError::Config(format!("Failed to serialize project config: {}", e)))?;
    atomic_write(&path, &content)?;
    Ok(())
}

pub fn read_source_config(source_dir: &Path) -> Result<SourceConfig, WatcherError> {
    let path = source_dir.join("config.toml");
    let content = fs::read_to_string(&path).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to read source config {}: {}",
            path.display(),
            e
        ))
    })?;
    toml::from_str(&content).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to parse source config {}: {}",
            path.display(),
            e
        ))
    })
}

pub fn write_source_config(source_dir: &Path, config: &SourceConfig) -> Result<(), WatcherError> {
    fs::create_dir_all(source_dir).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to create source directory {}: {}",
            source_dir.display(),
            e
        ))
    })?;
    let path = source_dir.join("config.toml");
    let content = toml::to_string_pretty(config)
        .map_err(|e| WatcherError::Config(format!("Failed to serialize source config: {}", e)))?;
    atomic_write(&path, &content)?;
    Ok(())
}

pub fn read_source_state(source_dir: &Path) -> Result<Option<SourceState>, WatcherError> {
    let path = source_dir.join("state.toml");
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to read source state {}: {}",
            path.display(),
            e
        ))
    })?;
    let state: SourceState = toml::from_str(&content).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to parse source state {}: {}",
            path.display(),
            e
        ))
    })?;
    Ok(Some(state))
}

pub fn write_source_state(source_dir: &Path, state: &SourceState) -> Result<(), WatcherError> {
    let path = source_dir.join("state.toml");
    let content = toml::to_string_pretty(state)
        .map_err(|e| WatcherError::Config(format!("Failed to serialize source state: {}", e)))?;
    atomic_write(&path, &content)?;
    Ok(())
}

pub fn atomic_write(path: &Path, content: &str) -> Result<(), WatcherError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let temp_path = dir.join(format!(
        ".{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("temp")
    ));
    let mut file = fs::File::create(&temp_path).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to create temp file {}: {}",
            temp_path.display(),
            e
        ))
    })?;
    file.write_all(content.as_bytes()).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to write temp file {}: {}",
            temp_path.display(),
            e
        ))
    })?;
    file.flush().map_err(|e| {
        WatcherError::Config(format!(
            "Failed to flush temp file {}: {}",
            temp_path.display(),
            e
        ))
    })?;
    fs::rename(&temp_path, path).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to rename {} to {}: {}",
            temp_path.display(),
            path.display(),
            e
        ))
    })?;
    Ok(())
}

#[cfg(unix)]
fn set_file_permissions(path: &Path) -> Result<(), WatcherError> {
    use std::os::unix::fs::PermissionsExt;
    let metadata = fs::metadata(path)
        .map_err(|e| WatcherError::Config(format!("Failed to get file metadata: {}", e)))?;
    let mut perms = metadata.permissions();
    perms.set_mode(0o600);
    fs::set_permissions(path, perms)
        .map_err(|e| WatcherError::Config(format!("Failed to set file permissions: {}", e)))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_file_permissions(_path: &Path) -> Result<(), WatcherError> {
    Ok(())
}

pub fn redact_secret(value: &Option<String>) -> String {
    match value {
        Some(_) => "[set]".to_string(),
        None => "[not set]".to_string(),
    }
}
