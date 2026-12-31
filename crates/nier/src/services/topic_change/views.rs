use crate::util::said::Said;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ChangeOut {
    pub id: Option<i64>,
    pub dry_run: bool,
    pub changed: bool,
    pub action: String,
    pub topic_id: Option<i64>,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said: Option<Said>,
    pub plan: Vec<String>,
    /// How the window says each line of `plan`; not sent to agents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_said: Vec<Said>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transcript_ids: Vec<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UndoOut {
    pub applied_id: i64,
    pub dry_run: bool,
    pub undone: bool,
    pub changes: Vec<String>,
    /// How the window says each line of `changes`; not sent to agents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes_said: Vec<Said>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AppliedView {
    pub id: i64,
    pub proposal_id: Option<i64>,
    pub action: String,
    pub topic_id: Option<i64>,
    pub topic: Option<String>,
    pub target: Option<String>,
    pub actor: String,
    pub applied: i64,
    pub undone: Option<i64>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<Said>,
}

impl UndoOut {
    /// As an agent reads it: the English alone.
    pub fn for_agent(self) -> UndoOut {
        UndoOut { changes_said: Vec::new(), ..self }
    }
}

impl ChangeOut {
    pub(super) fn saying(mut self, plan_said: Vec<Said>) -> ChangeOut {
        self.plan_said = plan_said;
        self
    }

    /// As an agent reads it: the English alone.
    pub fn for_agent(self) -> ChangeOut {
        ChangeOut { said: None, plan_said: Vec::new(), ..self }
    }
}
