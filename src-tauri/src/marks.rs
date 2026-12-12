//! Assignments the user marked as "not needed": items a teacher posted as an
//! upload assignment only to share a notice. The marks live in the data folder
//! (`assignment-marks.json`), so the app window and agents over MCP read the
//! same list. A mark never changes anything on Blackboard and can be removed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::timeutil::iso_now;

const FILE: &str = "assignment-marks.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mark {
    pub course_id: String,
    pub assignment_id: String,
    #[serde(default)]
    pub title: String,
    pub marked_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Store {
    #[serde(default)]
    not_needed: BTreeMap<String, Mark>,
}

fn key(course_id: &str, assignment_id: &str) -> String {
    format!("{course_id}:{assignment_id}")
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

fn load(data_dir: &Path) -> Store {
    std::fs::read_to_string(path(data_dir)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn save(data_dir: &Path, store: &Store) -> Result<(), String> {
    std::fs::create_dir_all(data_dir).map_err(|e| format!("The data folder could not be created: {e}"))?;
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    // Write beside the file and rename, so a crash never leaves half a file.
    let temp = data_dir.join(format!("{FILE}.tmp"));
    std::fs::write(&temp, format!("{text}\n")).map_err(|e| format!("The assignment marks could not be saved: {e}"))?;
    std::fs::rename(&temp, path(data_dir)).map_err(|e| format!("The assignment marks could not be saved: {e}"))
}

/// Every assignment marked as not needed.
pub fn not_needed(data_dir: &Path) -> Vec<Mark> {
    load(data_dir).not_needed.into_values().collect()
}

/// Mark or unmark one assignment. Returns the mark when it is set.
pub fn set_not_needed(data_dir: &Path, course_id: &str, assignment_id: &str, title: &str, value: bool) -> Result<Option<Mark>, String> {
    if course_id.trim().is_empty() || assignment_id.trim().is_empty() {
        return Err("No assignment was chosen.".into());
    }
    // The app window and an agent's MCP server may write at the same time: read and write under a file lock.
    std::fs::create_dir_all(data_dir).map_err(|e| format!("The data folder could not be created: {e}"))?;
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data_dir.join(format!("{FILE}.lock"))).map_err(|e| format!("The assignment marks could not be locked: {e}"))?;
    lock.lock().map_err(|e| format!("The assignment marks could not be locked: {e}"))?;
    let mut store = load(data_dir);
    let id = key(course_id, assignment_id);
    let mark = if value {
        let mark = store.not_needed.get(&id).cloned().unwrap_or_else(|| Mark { course_id: course_id.into(), assignment_id: assignment_id.into(), title: title.into(), marked_at: iso_now() });
        store.not_needed.insert(id, mark.clone());
        Some(mark)
    } else {
        store.not_needed.remove(&id);
        None
    };
    save(data_dir, &store)?;
    Ok(mark)
}

/// Add `notNeeded` and `notNeededAt` to every assignment in a scan or list (`courseId` and `id` identify it).
pub fn annotate(data_dir: &Path, assignments: &mut Value) {
    let store = load(data_dir);
    let Some(list) = assignments.as_array_mut() else { return };
    for assignment in list {
        let mark = store.not_needed.get(&key(assignment["courseId"].as_str().unwrap_or(""), assignment["id"].as_str().unwrap_or("")));
        if let Some(object) = assignment.as_object_mut() {
            object.insert("notNeeded".into(), json!(mark.is_some()));
            object.insert("notNeededAt".into(), json!(mark.map(|m| m.marked_at.clone())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_round_trip_and_annotate_assignments() {
        let dir = tempfile::tempdir().unwrap();
        let mut list = json!([{ "id": "_9_1", "courseId": "_7_1" }, { "id": "_8_1", "courseId": "_7_1" }]);
        annotate(dir.path(), &mut list);
        assert_eq!(list[0]["notNeeded"], false);

        let mark = set_not_needed(dir.path(), "_7_1", "_9_1", "Notice", true).unwrap().unwrap();
        // Marking again keeps the first time.
        assert_eq!(set_not_needed(dir.path(), "_7_1", "_9_1", "Notice", true).unwrap().unwrap().marked_at, mark.marked_at);
        annotate(dir.path(), &mut list);
        assert_eq!((list[0]["notNeeded"].as_bool(), list[1]["notNeeded"].as_bool()), (Some(true), Some(false)));
        assert_eq!(list[0]["notNeededAt"], json!(mark.marked_at));
        assert_eq!(not_needed(dir.path()).len(), 1);

        assert!(set_not_needed(dir.path(), "_7_1", "_9_1", "", false).unwrap().is_none());
        annotate(dir.path(), &mut list);
        assert_eq!(list[0]["notNeeded"], false);
        assert!(set_not_needed(dir.path(), "", "_9_1", "", true).is_err());
    }
}
