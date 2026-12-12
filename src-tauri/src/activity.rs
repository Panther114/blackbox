//! What a running workflow is doing, readable from other Blackbox processes.
//! The run lock (`runlock.rs`) says only that something is running; beside it
//! the holder keeps `<lock>.status.json` with the operation, its phase,
//! progress and an estimated finish time, so a "busy" answer can tell an agent
//! how long to wait instead of making it retry blindly.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::runlock::{SUBMISSIONS_LOCK, WORKFLOW_LOCK};
use crate::timeutil::{iso_from_millis, now_millis};

const WRITE_EVERY: Duration = Duration::from_millis(500);

#[derive(Clone)]
struct Run {
    operation: String,
    started_at: i64,
    phase: String,
    phase_started_at: i64,
    completed: u64,
    total: u64,
    current: String,
    written: Option<Instant>,
}

fn runs() -> &'static Mutex<HashMap<PathBuf, Run>> {
    static RUNS: OnceLock<Mutex<HashMap<PathBuf, Run>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn process_kind() -> &'static Mutex<&'static str> {
    static KIND: OnceLock<Mutex<&'static str>> = OnceLock::new();
    KIND.get_or_init(|| Mutex::new("app"))
}

/// Who this process is in status files: "app" (the window) or "agent" (the MCP server).
pub fn set_process(kind: &'static str) {
    *process_kind().lock().unwrap() = kind;
}

fn status_path(dir: &Path, lock: &str) -> PathBuf {
    dir.join(format!("{lock}.status.json"))
}

fn write(path: &Path, run: &Run) {
    let record = json!({
        "operation": run.operation,
        "process": *process_kind().lock().unwrap(),
        "pid": std::process::id(),
        "startedAt": run.started_at,
        "phase": run.phase,
        "phaseStartedAt": run.phase_started_at,
        "completed": run.completed,
        "total": run.total,
        "current": run.current,
        "updatedAt": now_millis(),
    });
    let _ = std::fs::write(path, record.to_string());
}

/// A run took the lock: record what it is.
pub fn begin(dir: &Path, lock: &str, operation: &str) {
    let now = now_millis();
    let run = Run { operation: operation.into(), started_at: now, phase: "Starting".into(), phase_started_at: now, completed: 0, total: 0, current: String::new(), written: Some(Instant::now()) };
    let path = status_path(dir, lock);
    write(&path, &run);
    runs().lock().unwrap().insert(path, run);
}

/// The run let go of the lock.
pub fn end(dir: &Path, lock: &str) {
    let path = status_path(dir, lock);
    if runs().lock().unwrap().remove(&path).is_some() {
        let _ = std::fs::remove_file(path);
    }
}

/// Progress of the run that holds `lock` in this process; ignored when this process holds none.
pub fn progress(dir: &Path, lock: &str, phase: &str, completed: Option<u64>, total: Option<u64>, current: Option<&str>) {
    let path = status_path(dir, lock);
    let mut runs = runs().lock().unwrap();
    let Some(run) = runs.get_mut(&path) else { return };
    let changed = run.phase != phase;
    if changed {
        run.phase = phase.into();
        run.phase_started_at = now_millis();
        run.completed = 0;
        run.total = 0;
    }
    match completed {
        Some(value) => run.completed = value,
        None if !changed => run.completed += 1,
        None => {}
    }
    if let Some(total) = total {
        run.total = total;
    }
    if let Some(current) = current {
        run.current = current.into();
    }
    if changed || run.written.is_none_or(|at| at.elapsed() >= WRITE_EVERY) {
        run.written = Some(Instant::now());
        write(&path, run);
    }
}

/// Follow the workflow events that carry progress.
pub fn observe(dir: &Path, name: &str, payload: &Value) {
    let number = |key: &str| payload.get(key).and_then(Value::as_u64);
    let text = |key: &str| payload.get(key).and_then(Value::as_str).filter(|s| !s.is_empty());
    match name {
        "login:start" => progress(dir, WORKFLOW_LOCK, "Signing in", Some(0), Some(0), None),
        "files:discovery:start" => progress(dir, WORKFLOW_LOCK, "Reading courses for files", Some(0), number("courseCount"), None),
        "files:discovery:progress" => progress(dir, WORKFLOW_LOCK, "Reading courses for files", number("completed"), number("total"), text("currentCourse")),
        "files:metadata:progress" => progress(dir, WORKFLOW_LOCK, "Checking file details", number("completed"), number("total"), None),
        "instructions:discovery:progress" => progress(dir, WORKFLOW_LOCK, "Reading course text", number("completed"), number("total"), text("currentCourse")),
        "download:complete" | "download:skip" | "download:error" | "download:rejected" => progress(dir, WORKFLOW_LOCK, "Downloading files", None, None, text("filename")),
        "submissions:scan" => match text("phase") {
            Some("login") => progress(dir, SUBMISSIONS_LOCK, "Signing in", Some(0), Some(0), None),
            _ => progress(dir, SUBMISSIONS_LOCK, "Scanning assignments", number("completed"), number("total"), text("currentCourse")),
        },
        "submission:progress" => progress(dir, SUBMISSIONS_LOCK, &format!("Submitting ({})", text("step").unwrap_or("working")), Some(0), Some(0), None),
        _ => {}
    }
}

/// The running work recorded under `lock`, with an estimated finish time; none when nothing holds the lock.
pub fn read(dir: &Path, lock: &str) -> Option<Value> {
    if !crate::runlock::is_held(dir, lock) {
        return None;
    }
    let text = std::fs::read_to_string(status_path(dir, lock)).ok();
    let Some(record) = text.and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
        return Some(json!({ "operation": "unknown", "lock": lock, "message": "Another Blackbox process holds the lock but has not reported its progress." }));
    };
    let now = now_millis();
    let number = |key: &str| record.get(key).and_then(Value::as_i64).unwrap_or(0);
    let (completed, total, phase_started) = (number("completed"), number("total"), number("phaseStartedAt"));
    let estimate = (completed > 0 && total > completed && phase_started > 0).then(|| now + (now - phase_started) * (total - completed) / completed);
    Some(json!({
        "lock": lock,
        "operation": record["operation"],
        "process": record["process"],
        "pid": record["pid"],
        "startedAt": iso_from_millis(number("startedAt")),
        "runningForSeconds": (now - number("startedAt")).max(0) / 1000,
        "phase": record["phase"],
        "progress": { "completed": completed, "total": total, "current": record["current"] },
        "updatedAt": iso_from_millis(number("updatedAt")),
        "estimatedFinishAt": estimate.map(iso_from_millis),
        "estimatedSecondsLeft": estimate.map(|at| (at - now).max(0) / 1000),
        "estimateNote": "Estimated from the speed of the current phase; later phases (such as downloading after scanning) add time.",
    }))
}

/// Everything running across Blackbox processes.
pub fn running(dir: &Path) -> Vec<Value> {
    [WORKFLOW_LOCK, SUBMISSIONS_LOCK].iter().filter_map(|lock| read(dir, lock)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_running_operation_with_progress_and_an_estimate() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path(), WORKFLOW_LOCK).is_none());
        let lock = crate::runlock::acquire(dir.path(), WORKFLOW_LOCK, "busy").unwrap();
        begin(dir.path(), WORKFLOW_LOCK, "File download");
        observe(dir.path(), "files:discovery:progress", &json!({ "completed": 2, "total": 8, "currentCourse": "Math" }));
        let status = read(dir.path(), WORKFLOW_LOCK).unwrap();
        assert_eq!(status["operation"], "File download");
        assert_eq!(status["phase"], "Reading courses for files");
        assert_eq!(status["progress"]["completed"], 2);
        assert_eq!(status["progress"]["total"], 8);
        assert!(status["estimatedFinishAt"].is_string());
        assert_eq!(running(dir.path()).len(), 1);
        end(dir.path(), WORKFLOW_LOCK);
        drop(lock);
        assert!(read(dir.path(), WORKFLOW_LOCK).is_none());
        assert!(!status_path(dir.path(), WORKFLOW_LOCK).exists());
    }
}
