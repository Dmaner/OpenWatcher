use anyhow::{Context, Result};
use std::fs;
use std::path::Path;

pub struct LockFile {
    path: std::path::PathBuf,
}

impl LockFile {
    pub fn acquire(project_path: &Path) -> Result<Self> {
        let lock_path = project_path.join(".watcher.lock");
        if lock_path.exists() {
            match fs::read_to_string(&lock_path) {
                Ok(content) => {
                    if let Ok(pid) = content.trim().parse::<u32>() {
                        if pid_alive(pid) {
                            return Err(anyhow::anyhow!(
                                "Another watcher run is in progress (PID: {}). \
                                 If you are sure no other run is active, delete {} and try again.",
                                pid,
                                lock_path.display()
                            ));
                        }
                    }
                }
                Err(_) => {}
            }
            // Stale lock, remove it
            fs::remove_file(&lock_path).ok();
        }

        let pid = std::process::id();
        fs::write(&lock_path, pid.to_string())
            .with_context(|| format!("Failed to create lock file: {}", lock_path.display()))?;

        Ok(Self {
            path: lock_path,
        })
    }

    pub fn release(&self) {
        fs::remove_file(&self.path).ok();
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        self.release();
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

pub fn setup_signal_handler() -> Result<()> {
    // Signal handling is set up in main() via tokio
    Ok(())
}
