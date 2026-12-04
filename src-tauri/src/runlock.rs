//! Locks shared between processes. The app window and an agent's MCP server
//! (`blackbox --mcp`) are separate processes that use the same settings,
//! ledger and Blackboard account; an operating-system file lock keeps one
//! Blackboard workflow (and one submission) running at a time across both.
//! The lock is released when the file handle closes, including when the
//! process exits or crashes.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

/// Lock file for download, course and export workflows.
pub const WORKFLOW_LOCK: &str = "workflow.lock";
/// Lock file for submission scans and uploads.
pub const SUBMISSIONS_LOCK: &str = "submissions.lock";

fn open(dir: &Path, name: &str) -> Result<File, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("The data folder could not be created: {e}"))?;
    OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(name)).map_err(|e| format!("The lock file could not be opened: {e}"))
}

/// Take the named lock, or explain that another Blackbox process holds it.
pub fn acquire(dir: &Path, name: &str, busy_message: &str) -> Result<File, String> {
    let file = open(dir, name)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(busy_message.to_string()),
        Err(TryLockError::Error(error)) => Err(format!("The lock file could not be locked: {error}")),
    }
}

/// Whether another handle (in this or another process) holds the named lock.
pub fn is_held(dir: &Path, name: &str) -> bool {
    match open(dir, name) {
        Ok(file) => matches!(file.try_lock(), Err(TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_holder_is_refused_until_the_first_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let first = acquire(dir.path(), WORKFLOW_LOCK, "busy").unwrap();
        assert!(is_held(dir.path(), WORKFLOW_LOCK));
        assert_eq!(acquire(dir.path(), WORKFLOW_LOCK, "busy").unwrap_err(), "busy");
        assert!(acquire(dir.path(), SUBMISSIONS_LOCK, "busy").is_ok(), "locks are independent");
        drop(first);
        assert!(!is_held(dir.path(), WORKFLOW_LOCK));
        assert!(acquire(dir.path(), WORKFLOW_LOCK, "busy").is_ok());
    }
}
