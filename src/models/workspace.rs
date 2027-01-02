use std::fmt;
use std::str::FromStr;

use laravel::auth::policy;
use laravel::db;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::{Timestamp, civil::Date};
use serde::{Deserialize, Serialize};

use crate::accounting::PHILIPPINES;
use crate::models::User;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRole {
    Owner,
    Admin,
    Accountant,
    Bookkeeper,
    Viewer,
}

impl WorkspaceRole {
    pub const ALL: [WorkspaceRole; 5] = [
        WorkspaceRole::Owner,
        WorkspaceRole::Admin,
        WorkspaceRole::Accountant,
        WorkspaceRole::Bookkeeper,
        WorkspaceRole::Viewer,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Accountant => "accountant",
            Self::Bookkeeper => "bookkeeper",
            Self::Viewer => "viewer",
        }
    }

    pub fn can_delete_workspace(self) -> bool {
        matches!(self, Self::Owner)
    }

    pub fn can_manage_owners(self) -> bool {
        matches!(self, Self::Owner)
    }

    pub fn can_manage_members(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    pub fn can_manage_settings(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    pub fn can_manage_webhooks(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    pub fn can_manage_coa(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Accountant)
    }

    pub fn can_close_periods(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Accountant)
    }

    pub fn can_draft_journals(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Accountant | Self::Bookkeeper)
    }

    pub fn can_post_journals(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Accountant)
    }

    pub fn can_manage_migration(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Accountant)
    }

    pub fn can_void_or_reverse_journals(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Accountant)
    }

    pub fn can_reconcile(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Accountant | Self::Bookkeeper)
    }

    pub fn can_view(self) -> bool {
        true
    }
}

impl fmt::Display for WorkspaceRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WorkspaceRole {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "owner" => Ok(Self::Owner),
            "admin" => Ok(Self::Admin),
            "accountant" => Ok(Self::Accountant),
            "bookkeeper" => Ok(Self::Bookkeeper),
            "viewer" => Ok(Self::Viewer),
            other => Err(format!("invalid workspace role: {other}")),
        }
    }
}

#[model(route_key = "slug")]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub functional_currency: String,
    pub country_code: Option<String>,
    pub timezone: String,
    pub fiscal_year_start_month: i16,
    pub coa_preset: Option<String>,
    pub tax_id: Option<String>,
    /// A practice business sends nothing out. It is said only when the business is made.
    pub is_practice: bool,
    pub books_closed_through: Option<Date>,
    pub created_by: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct WorkspaceMember {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub user_id: i64,
    pub role: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// What leaves a business for somebody, or for another program.
#[derive(Clone, Copy)]
pub enum GoesOut {
    /// A key or an address for another program.
    Connection,
    /// A key for an AI provider, or the address of one.
    AiConnection,
    Invitation,
}

impl Workspace {
    /// Decided: this is the one place that says what a practice business may not send, so nothing that is made up in it
    /// goes out. The price is that a connection or an invitation can only be tried in a real business.
    pub async fn assert_may_send(workspace_id: Uuid, what: GoesOut) -> laravel::Result<()> {
        let is_practice: Option<bool> = db::query!("SELECT is_practice FROM workspaces WHERE id = {workspace_id}")
            .scalar()
            .await?;
        match (is_practice, what) {
            (Some(false), _) => Ok(()),
            (Some(true), GoesOut::Connection) => {
                laravel::abort!(422, "This business is only for practice. Nothing goes out.")
            }
            (Some(true), GoesOut::AiConnection) => laravel::abort!(
                422,
                "This business is only for practice. Nothing goes out, so no AI connection can be added."
            ),
            (Some(true), GoesOut::Invitation) => laravel::abort!(
                422,
                "This business is only for practice. Nothing goes out, so nobody can be invited."
            ),
            (None, _) => Err(laravel::Error::msg("Workspace not found")),
        }
    }

    pub fn is_philippine(&self) -> bool {
        self.country_code.as_deref() == Some(PHILIPPINES)
    }

    /// The month in which the business year starts. The database allows 1 to 12.
    pub fn year_start_month(&self) -> i8 {
        self.fiscal_year_start_month as i8
    }
}

impl WorkspaceMember {
    pub fn parsed_role(&self) -> laravel::Result<WorkspaceRole> {
        self.role.parse::<WorkspaceRole>().map_err(laravel::Error::msg)
    }

    /// Keeps the member and their role until the transaction ends. A removal waits for it, so that it also finds the
    /// tokens and webhooks that this transaction turns on.
    pub async fn hold_role(workspace_id: Uuid, user_id: i64, role: WorkspaceRole) -> laravel::Result<()> {
        let role = role.as_str();
        let held: Option<Uuid> = db::query!(
            "SELECT id FROM workspace_members
             WHERE workspace_id = {workspace_id} AND user_id = {user_id} AND role = {role}
             FOR SHARE"
        )
        .scalar()
        .await?;
        if held.is_none() {
            return Err(laravel::Error::msg(
                "Your role has just changed. Reload the page and try again.",
            ));
        }
        Ok(())
    }

    /// Application-level last-owner guard complementing the Postgres trigger. It locks all owners, so that two of them
    /// who leave at the same moment wait for each other.
    pub async fn ensure_not_last_owner(workspace_id: Uuid, member_id: Uuid) -> laravel::Result<()> {
        let owners: Vec<Uuid> = db::query!(
            "SELECT id FROM workspace_members
             WHERE workspace_id = {workspace_id} AND role = 'owner'
             ORDER BY id
             FOR NO KEY UPDATE"
        )
        .select_as()
        .await?;

        if owners.iter().all(|id| *id == member_id) {
            laravel::abort!(422, "Workspace must retain at least one owner");
        }

        Ok(())
    }
}

#[model]
pub struct WorkspaceInvitation {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub email: String,
    pub role: String,
    #[serde(skip)]
    pub token_hash: String,
    pub invited_by: i64,
    pub expires_at: Timestamp,
    pub accepted_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct WorkspaceSecret {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub secret_type: String,
    #[serde(skip)]
    pub encrypted_value: String,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub struct WorkspacePolicy;

#[policy]
impl WorkspacePolicy {
    pub async fn view(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace).await?.is_some())
    }

    pub async fn delete_workspace(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_delete_workspace))
    }

    pub async fn manage_owners(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_manage_owners))
    }

    pub async fn manage_members(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_manage_members))
    }

    pub async fn manage_settings(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_manage_settings))
    }

    pub async fn manage_webhooks(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_manage_webhooks))
    }

    pub async fn manage_coa(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_manage_coa))
    }

    pub async fn close_periods(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_close_periods))
    }

    pub async fn draft_journals(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_draft_journals))
    }

    pub async fn post_journals(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_post_journals))
    }

    pub async fn manage_migration(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_manage_migration))
    }

    pub async fn void_or_reverse_journals(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_void_or_reverse_journals))
    }

    pub async fn reconcile(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Ok(Self::role_for(user, workspace)
            .await?
            .is_some_and(WorkspaceRole::can_reconcile))
    }
}

impl WorkspacePolicy {
    async fn role_for(user: &User, workspace: &Workspace) -> laravel::Result<Option<WorkspaceRole>> {
        let user_id = user.id as i64;
        let workspace_id = workspace.id;
        let role: Option<String> = crate::tenancy::with_admin_context(async move || {
            db::query!(
                "SELECT role FROM workspace_members
                 WHERE workspace_id = {workspace_id} AND user_id = {user_id}"
            )
            .scalar()
            .await
        })
        .await?;

        role.map(|r| r.parse::<WorkspaceRole>().map_err(laravel::Error::msg))
            .transpose()
    }
}
