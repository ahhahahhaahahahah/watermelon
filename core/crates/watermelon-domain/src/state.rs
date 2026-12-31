//! Job and task state machines.
//!
//! States are explicit and transitions are validated in one place. Persistence
//! stores the state name; no caller is allowed to write an arbitrary state.

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Draft,
    Probing,
    Ready,
    Queued,
    Running,
    Completed,
    CompletedWithErrors,
    Failed,
    Canceled,
    Paused,
    Interrupted,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Probing => "probing",
            Self::Ready => "ready",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::CompletedWithErrors => "completed_with_errors",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Paused => "paused",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "draft" => Self::Draft,
            "probing" => Self::Probing,
            "ready" => Self::Ready,
            "queued" => Self::Queued,
            "running" => Self::Running,
            "completed" => Self::Completed,
            "completed_with_errors" => Self::CompletedWithErrors,
            "failed" => Self::Failed,
            "canceled" => Self::Canceled,
            "paused" => Self::Paused,
            "interrupted" => Self::Interrupted,
            _ => return None,
        })
    }

    /// States in which the job may still produce work.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Paused | Self::Interrupted
        )
    }

    /// States after which no further transition happens without user action.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::CompletedWithErrors | Self::Failed | Self::Canceled
        )
    }

    pub fn can_transition_to(self, next: JobState) -> bool {
        use JobState::*;
        match self {
            Draft => matches!(next, Probing | Canceled),
            Probing => matches!(next, Ready | Queued | Failed | Canceled),
            Ready => matches!(next, Queued | Canceled),
            // A job can settle before its first task starts: every item can be
            // skipped or fail on a missing output folder or toolchain.
            Queued => matches!(
                next,
                Running
                    | Paused
                    | Canceled
                    | Interrupted
                    | Completed
                    | CompletedWithErrors
                    | Failed
            ),
            Running => matches!(
                next,
                Completed | CompletedWithErrors | Failed | Paused | Canceled | Interrupted
            ),
            Paused => matches!(
                next,
                Queued | Canceled | Completed | CompletedWithErrors | Failed
            ),
            Interrupted => matches!(next, Queued | Canceled | Failed),
            // A failed job can be retried by the user. The automatic settle
            // path never performs this transition. A job whose source never
            // resolved returns to probing so the same admitted row can retry.
            CompletedWithErrors => matches!(next, Queued),
            Failed => matches!(next, Queued | Probing),
            Completed | Canceled => false,
        }
    }

    pub fn transition(self, next: JobState) -> Result<JobState, DomainError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(DomainError::InvalidTransition {
                from: self.as_str().to_string(),
                to: next.as_str().to_string(),
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Pending,
    Running,
    Finalizing,
    Completed,
    Failed,
    Paused,
    Canceling,
    Canceled,
    Interrupted,
    Skipped,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Finalizing => "finalizing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Paused => "paused",
            Self::Canceling => "canceling",
            Self::Canceled => "canceled",
            Self::Interrupted => "interrupted",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "pending" => Self::Pending,
            "running" => Self::Running,
            "finalizing" => Self::Finalizing,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "paused" => Self::Paused,
            "canceling" => Self::Canceling,
            "canceled" => Self::Canceled,
            "interrupted" => Self::Interrupted,
            "skipped" => Self::Skipped,
            _ => return None,
        })
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Canceled | Self::Skipped
        )
    }

    pub fn can_transition_to(self, next: TaskState) -> bool {
        use TaskState::*;
        match self {
            // A task can fail before it starts: the output folder can be
            // missing and the toolchain can be incomplete.
            Pending => matches!(next, Running | Skipped | Canceled | Paused | Failed),
            // A transient failure returns the task to the queue for another
            // attempt without a new user action.
            Running => matches!(
                next,
                Pending | Finalizing | Failed | Paused | Canceled | Canceling | Interrupted
            ),
            Finalizing => matches!(next, Completed | Failed | Interrupted | Canceled),
            Failed => matches!(next, Pending | Canceled),
            Paused => matches!(next, Pending | Canceled),
            Interrupted => matches!(next, Pending | Failed | Canceled),
            Canceling => matches!(next, Canceled | Failed),
            Completed | Canceled | Skipped => false,
        }
    }

    pub fn transition(self, next: TaskState) -> Result<TaskState, DomainError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(DomainError::InvalidTransition {
                from: self.as_str().to_string(),
                to: next.as_str().to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_job_never_restarts() {
        assert!(!JobState::Completed.can_transition_to(JobState::Queued));
        assert!(!JobState::Canceled.can_transition_to(JobState::Queued));
    }

    #[test]
    fn a_failed_job_can_be_retried() {
        assert!(JobState::Failed.can_transition_to(JobState::Queued));
        assert!(JobState::CompletedWithErrors.can_transition_to(JobState::Queued));
    }

    #[test]
    fn a_finalizing_task_can_be_interrupted_by_shutdown() {
        assert!(TaskState::Finalizing.can_transition_to(TaskState::Interrupted));
    }

    #[test]
    fn a_finished_task_is_terminal() {
        assert!(!TaskState::Completed.can_transition_to(TaskState::Pending));
        assert!(!TaskState::Canceled.can_transition_to(TaskState::Pending));
    }

    #[test]
    fn a_running_task_can_be_queued_again_for_a_retry() {
        assert!(TaskState::Running.can_transition_to(TaskState::Pending));
    }

    #[test]
    fn a_task_can_fail_before_it_starts() {
        assert!(TaskState::Pending.can_transition_to(TaskState::Failed));
    }

    #[test]
    fn a_queued_job_can_settle_without_running() {
        assert!(JobState::Queued.can_transition_to(JobState::Failed));
        assert!(JobState::Queued.can_transition_to(JobState::Completed));
        assert!(JobState::Queued.can_transition_to(JobState::CompletedWithErrors));
    }
}
