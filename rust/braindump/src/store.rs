//! Task store: the single-active-task invariant.
//!
//! Entries are filed in the model chosen order and promoted by
//! insertion order: only the head is ever active, and a new dump
//! never yanks a task the user is mid-step on — the new head waits
//! in the hidden reserve behind it. In-memory store plus an
//! optional JSON snapshot file (BRAINDUMP_STATE_FILE), which fits
//! the local-first shape of the Lemonade build: one user, one
//! machine, no database server.

use crate::triage::TaskDraft;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    InProgress,
    Completed,
    Archived,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    pub user: String,
    pub title: String,
    pub first_micro_step: String,
    pub estimated_minutes: i64,
    pub energy_required: String,
    pub status: TaskStatus,
}

impl Task {
    pub fn out(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "title": self.title,
            "first_micro_step": self.first_micro_step,
            "estimated_minutes": self.estimated_minutes,
            "energy_required": self.energy_required,
        })
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Snapshot {
    tasks: Vec<Task>,
    next_id: u64,
}

pub struct Store {
    tasks: Vec<Task>,
    next_id: u64,
    file: Option<PathBuf>,
}

impl Store {
    pub fn load() -> Self {
        let file = std::env::var("BRAINDUMP_STATE_FILE")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut store = Store {
            tasks: Vec::new(),
            next_id: 1,
            file,
        };
        if let Some(path) = &store.file {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(snap) = serde_json::from_str::<Snapshot>(&text) {
                    store.tasks = snap.tasks;
                    store.next_id = snap.next_id.max(1);
                }
            }
        }
        store
    }

    fn save(&self) {
        if let Some(path) = &self.file {
            let snap = Snapshot {
                tasks: self.tasks.clone(),
                next_id: self.next_id,
            };
            if let Ok(text) = serde_json::to_string(&snap) {
                let _ = std::fs::write(path, text);
            }
        }
    }

    pub fn get_active(&self, user: &str) -> Option<Task> {
        self.tasks
            .iter()
            .find(|t| t.user == user && t.status == TaskStatus::InProgress)
            .cloned()
    }

    pub fn reserve_count(&self, user: &str) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.user == user && t.status == TaskStatus::Queued)
            .count()
    }

    pub fn live_titles(&self, user: &str) -> Vec<String> {
        self.tasks
            .iter()
            .filter(|t| {
                t.user == user
                    && matches!(t.status, TaskStatus::Queued | TaskStatus::InProgress)
            })
            .map(|t| t.title.clone())
            .collect()
    }

    pub fn get_owned(&self, user: &str, id: u64) -> Option<Task> {
        self.tasks
            .iter()
            .find(|t| t.user == user && t.id == id)
            .cloned()
    }

    /// Insert entries in the model order. If the user has no active
    /// task, the first entry activates; otherwise everything waits in
    /// the reserve. Returns (filed tasks, active task, activated).
    pub fn persist_filed(
        &mut self,
        user: &str,
        entries: Vec<TaskDraft>,
    ) -> (Vec<Task>, Option<Task>, bool) {
        let mut filed: Vec<Task> = Vec::new();
        for e in entries {
            let task = Task {
                id: self.next_id,
                user: user.to_string(),
                title: e.title,
                first_micro_step: e.first_micro_step,
                estimated_minutes: e.estimated_minutes,
                energy_required: e.energy_required,
                status: TaskStatus::Queued,
            };
            self.next_id += 1;
            self.tasks.push(task.clone());
            filed.push(task);
        }
        let mut activated = false;
        if self.get_active(user).is_none() {
            if let Some(first) = filed.first() {
                let id = first.id;
                self.set_status(id, TaskStatus::InProgress);
                activated = true;
                if let Some(f) = filed.first_mut() {
                    f.status = TaskStatus::InProgress;
                }
            }
        }
        let active = self.get_active(user);
        self.save();
        (filed, active, activated)
    }

    pub fn set_status(&mut self, id: u64, status: TaskStatus) {
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.status = status;
        }
    }

    /// Promote the oldest queued task (insertion order is priority),
    /// optionally skipping one id. Returns the new active task.
    pub fn promote_next(&mut self, user: &str, exclude_id: Option<u64>) -> Option<Task> {
        let candidate = self
            .tasks
            .iter()
            .filter(|t| {
                t.user == user
                    && t.status == TaskStatus::Queued
                    && Some(t.id) != exclude_id
            })
            .min_by_key(|t| t.id)
            .map(|t| t.id);
        if let Some(id) = candidate {
            self.set_status(id, TaskStatus::InProgress);
        }
        let active = self.get_active(user);
        self.save();
        active
    }

    pub fn complete(&mut self, user: &str, id: u64) -> Result<(Task, Option<Task>, bool), String> {
        let task = self
            .get_owned(user, id)
            .ok_or_else(|| "task not found".to_string())?;
        if task.status == TaskStatus::Archived {
            return Err("Archived tasks cannot be completed".to_string());
        }
        let already = task.status == TaskStatus::Completed;
        if !already {
            self.set_status(id, TaskStatus::Completed);
        }
        let next = match self.get_active(user) {
            Some(a) => Some(a),
            None => self.promote_next(user, None),
        };
        self.save();
        Ok((self.get_owned(user, id).unwrap(), next, already))
    }

    pub fn skip(
        &mut self,
        user: &str,
        id: u64,
        mode: &str,
    ) -> Result<(Task, Option<Task>, bool), String> {
        let task = self
            .get_owned(user, id)
            .ok_or_else(|| "task not found".to_string())?;
        if task.status == TaskStatus::Completed {
            return Err("Completed tasks cannot be skipped".to_string());
        }
        let already_archived = task.status == TaskStatus::Archived;
        if !already_archived {
            let target = if mode == "archive" {
                TaskStatus::Archived
            } else {
                TaskStatus::Queued
            };
            self.set_status(id, target);
        }
        let next = match self.get_active(user) {
            Some(a) => Some(a),
            // Never re-activate the just-skipped row: with an empty
            // reserve the surface honestly empties.
            None => self.promote_next(user, Some(id)),
        };
        self.save();
        Ok((self.get_owned(user, id).unwrap(), next, already_archived))
    }

    pub fn update_from_draft(&mut self, id: u64, draft: &TaskDraft) -> Option<Task> {
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            if !draft.title.is_empty() {
                t.title = draft.title.clone();
            }
            t.first_micro_step = draft.first_micro_step.clone();
            t.estimated_minutes = draft.estimated_minutes;
            t.energy_required = draft.energy_required.clone();
        }
        let out = self.tasks.iter().find(|t| t.id == id).cloned();
        self.save();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(title: &str) -> TaskDraft {
        TaskDraft {
            title: title.to_string(),
            first_micro_step: format!("Start {title}"),
            estimated_minutes: 15,
            energy_required: "medium".to_string(),
        }
    }

    fn store() -> Store {
        Store {
            tasks: Vec::new(),
            next_id: 1,
            file: None,
        }
    }

    #[test]
    fn first_filed_task_activates_and_rest_wait_in_reserve() {
        let mut store = store();
        let (filed, active, activated) =
            store.persist_filed("demo", vec![draft("one"), draft("two"), draft("three")]);
        assert_eq!(filed.len(), 3);
        assert!(activated);
        assert_eq!(active.unwrap().title, "one");
        assert_eq!(store.reserve_count("demo"), 2);
        assert_eq!(store.get_active("demo").unwrap().title, "one");
    }

    #[test]
    fn a_new_dump_never_yanks_the_active_task() {
        let mut store = store();
        store.persist_filed("demo", vec![draft("one")]);
        let (_, active, activated) = store.persist_filed("demo", vec![draft("two")]);
        assert!(!activated);
        assert_eq!(active.unwrap().title, "one");
        assert_eq!(store.reserve_count("demo"), 1);
    }

    #[test]
    fn completing_active_promotes_the_next_in_order() {
        let mut store = store();
        store.persist_filed("demo", vec![draft("one"), draft("two"), draft("three")]);
        let (task, next, already) = store.complete("demo", 1).unwrap();
        assert_eq!(task.status, TaskStatus::Completed);
        assert!(!already);
        assert_eq!(next.unwrap().title, "two");
        assert_eq!(store.reserve_count("demo"), 1);
    }

    #[test]
    fn archiving_active_promotes_the_next_and_hides_archived() {
        let mut store = store();
        store.persist_filed("demo", vec![draft("one"), draft("two")]);
        let (task, next, already) = store.skip("demo", 1, "archive").unwrap();
        assert_eq!(task.status, TaskStatus::Archived);
        assert!(!already);
        assert_eq!(next.unwrap().title, "two");
        assert_eq!(store.reserve_count("demo"), 0);
    }

    #[test]
    fn reserve_skip_does_not_re_activate_the_skipped_task() {
        let mut store = store();
        store.persist_filed("demo", vec![draft("one"), draft("two")]);
        let (task, next, _) = store.skip("demo", 1, "reserve").unwrap();
        assert_eq!(task.status, TaskStatus::Queued);
        assert_eq!(next.unwrap().title, "two");
        assert_eq!(store.get_active("demo").unwrap().title, "two");
    }

    #[test]
    fn tasks_are_scoped_to_their_user() {
        let mut store = store();
        store.persist_filed("alice", vec![draft("alice task")]);
        assert!(store.get_active("bob").is_none());
        assert_eq!(store.reserve_count("bob"), 0);
        assert_eq!(store.get_active("alice").unwrap().title, "alice task");
    }
}
