use crate::triage::TaskDraft;
use serde::{Deserialize, Serialize};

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

pub struct Store {
    tasks: Vec<Task>,
    next_id: u64,
}

impl Store {
    pub fn new() -> Self {
        Store { tasks: Vec::new(), next_id: 1 }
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

    pub fn persist_filed(
        &mut self,
        user: &str,
        entries: Vec<TaskDraft>,
    ) -> (Vec<Task>, Option<Task>, bool) {
        let mut filed = Vec::new();
        for e in entries {
            let task = Task {
                id: self.next_id,
                user: user.to_string(),
                title: e.title,
                first_micro_step: e.first_micro_step,
                estimated_minutes: e.estimated_minutes,
                energy_required: e.energy_required,
                status: TaskStatus::InProgress,
            };
            self.next_id += 1;
            self.tasks.push(task.clone());
            filed.push(task);
        }
        (filed, self.get_active(user), true)
    }
}
