use laravel::db;
use laravel::str::Uuid;

use super::{AiTaskSpec, ROUTABLE_TASKS};

/// What AI may do in a workspace. Every switch is on until somebody turns it off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiSwitch {
    Chat,
    Statements,
    BankCategories,
    RuleNotes,
}

impl AiSwitch {
    pub const ALL: [Self; 4] = [Self::Chat, Self::Statements, Self::BankCategories, Self::RuleNotes];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Statements => "statements",
            Self::BankCategories => "bank_categories",
            Self::RuleNotes => "rule_notes",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|switch| switch.as_str() == raw)
    }

    pub fn tasks(self) -> impl Iterator<Item = &'static AiTaskSpec> {
        ROUTABLE_TASKS.iter().filter(move |spec| spec.name.switch() == self)
    }

    /// Reads the switch in the caller's transaction.
    pub async fn is_on(self, workspace_id: Uuid) -> laravel::Result<bool> {
        let switch = self.as_str();
        let off: Option<Uuid> =
            db::query!("SELECT id FROM ai_off_switches WHERE workspace_id = {workspace_id} AND switch = {switch}")
                .scalar()
                .await?;
        Ok(off.is_none())
    }
}
