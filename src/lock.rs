use std::fs;
use std::path::Path;

use crate::models::WatcherError;

pub struct LockFile {
    path: std::path::PathBuf,
}

impl LockFile {
    pub fn acquire(project_path: &Path) -> Result<Self, WatcherError> {
        let lock_path = project_path.join(".watcher.lock");
        if lock_path.exists() {
            if let Ok(content) = fs::read_to_string(&lock_path) {
                if let Ok(pid) = content.trim().parse::<u32>() {
                    if pid_alive(pid) {
                        return Err(WatcherError::Usage(
                            format!(
                                "Another watcher run is in progress (PID: {}). \
                                 If you are sure no other run is active, delete {} and try again.",
                                pid,
                                lock_path.display()
                            )
                        ));
                    }
                }
            }
            fs::remove_file(&lock_path).ok();
        }

        let pid = std::process::id();
        fs::write(&lock_path, pid.to_string())
            .map_err(|e| WatcherError::Config(format!("Failed to create lock file: {}", e)))?;

        Ok(Self { path: lock_path })
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        fs::remove_file(&self.path).ok();
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(not(unix))]
fn pid_alive(_pid: u32) -> bool {
    true
}
