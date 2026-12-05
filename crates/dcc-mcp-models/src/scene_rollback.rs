//! Host-reported outcome of undoing a single failed scene modification.

use crate::ActionResultModelData;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Result of comparing the protected scene state with its pre-call values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneRollbackOutcome {
    /// Readback matched the entire protected pre-call state.
    Restored,
    /// Readback found a difference in the protected state.
    Residual,
    /// Available observations cannot establish either outcome.
    Indeterminate,
}

impl SceneRollbackOutcome {
    /// Classify scoped comparisons. Supply `None` for each unavailable check.
    pub fn from_readback(checks: impl IntoIterator<Item = Option<bool>>) -> Self {
        let mut saw_match = false;
        let mut missing = false;
        for check in checks {
            match check {
                Some(false) => return Self::Residual,
                Some(true) => saw_match = true,
                None => missing = true,
            }
        }
        if saw_match && !missing {
            Self::Restored
        } else {
            Self::Indeterminate
        }
    }
}

impl ActionResultModelData {
    /// Read and validate an opt-in rollback receipt from the wire context.
    pub fn rollback_outcome(&self) -> Result<Option<SceneRollbackOutcome>, String> {
        let Some(value) = self.context.get("rollback_outcome") else {
            return Ok(None);
        };
        if self.success {
            return Err("context.rollback_outcome requires a failed operation".into());
        }
        if !value.is_string() {
            return Err("context.rollback_outcome must be a string".into());
        }
        let outcome = SceneRollbackOutcome::deserialize(value)
            .map_err(|err| format!("invalid context.rollback_outcome: {err}"))?;
        let restored = outcome == SceneRollbackOutcome::Restored;
        let mutation = match outcome {
            SceneRollbackOutcome::Restored => Value::Bool(false),
            SceneRollbackOutcome::Residual => Value::Bool(true),
            SceneRollbackOutcome::Indeterminate => Value::Null,
        };
        for (key, expected) in [
            ("rollback_attempted", Value::Bool(true)),
            ("rollback_verified", Value::Bool(restored)),
            ("rolled_back", Value::Bool(restored)),
            ("mutation_applied", mutation),
        ] {
            if self
                .context
                .get(key)
                .is_some_and(|actual| actual != &expected)
            {
                return Err(format!(
                    "context.{key} conflicts with rollback_outcome={value}"
                ));
            }
        }
        Ok(Some(outcome))
    }
}
