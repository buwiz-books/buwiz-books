use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde_json::json;

use crate::accounting::date_in_timezone;
use crate::events::{PeriodClosed, PeriodReopened, now_iso8601};
use crate::migration::write_authority::assert_operational_write_allowed;

pub struct PeriodCloseService;

impl PeriodCloseService {
    /// Locks the workspace row at the canonical period/currency guard level before a mutation
    /// takes row-level journal locks. Reacquisition inside one transaction is reentrant.
    pub(crate) async fn lock_workspace_for_share(workspace_id: Uuid) -> laravel::Result<()> {
        db::query!("SELECT id FROM workspaces WHERE id = {workspace_id} FOR SHARE")
            .statement()
            .await?;
        Ok(())
    }

    /// The day until which the books are closed. A caller that writes takes `lock_workspace_for_share` first, so that the
    /// day stays as it is until the transaction ends.
    pub(crate) async fn closed_through(workspace_id: Uuid) -> laravel::Result<Option<Date>> {
        let closed_through: Option<Option<Date>> =
            db::query!("SELECT books_closed_through FROM workspaces WHERE id = {workspace_id}")
                .scalar()
                .await?;
        Ok(closed_through.flatten())
    }

    /// Centralized period-lock guard. Selects the workspace row `FOR SHARE` inside the active
    /// transaction so a concurrent period close cannot race a posting/amendment.
    pub async fn assert_date_open(workspace_id: Uuid, date: Date) -> laravel::Result<()> {
        let closed_through: Option<Date> = db::query!(
            "SELECT books_closed_through
             FROM workspaces
             WHERE id = {workspace_id}
             FOR SHARE"
        )
        .scalar()
        .await?
        .flatten();

        if let Some(closed) = closed_through
            && date <= closed
        {
            return Err(laravel::Error::msg(format!(
                "Period locked: date {date} is on or before books_closed_through ({closed})"
            )));
        }

        Ok(())
    }

    /// Checks BOTH `old_date` and `new_date` so drafts cannot be moved out of or into a closed period.
    pub async fn assert_date_change_open(workspace_id: Uuid, old_date: Date, new_date: Date) -> laravel::Result<()> {
        Self::assert_date_open(workspace_id, old_date).await?;
        if new_date != old_date {
            Self::assert_date_open(workspace_id, new_date).await?;
        }
        Ok(())
    }

    /// Advances `books_closed_through` forward to `closed_through`, at most to today in the timezone of the business, and
    /// writes an immutable audit log.
    pub async fn close_period(workspace_id: Uuid, closed_through: Date, actor_user_id: i64) -> laravel::Result<Date> {
        assert_operational_write_allowed(workspace_id).await?;
        #[derive(db::FromRow)]
        struct LockedWorkspace {
            books_closed_through: Option<Date>,
            timezone: String,
        }

        let workspace: LockedWorkspace = db::query!(
            "SELECT books_closed_through, timezone
             FROM workspaces
             WHERE id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
        let current = workspace.books_closed_through;

        let today = date_in_timezone(laravel::now().timestamp(), &workspace.timezone);
        if closed_through > today {
            return Err(laravel::Error::msg(format!(
                "The books can be closed through today ({today}) at the latest"
            )));
        }
        if let Some(prev) = current
            && closed_through < prev
        {
            return Err(laravel::Error::msg(format!(
                "Cannot close period to {closed_through} earlier than current closed date {prev}; use reopen instead"
            )));
        }

        db::query!(
            "UPDATE workspaces
             SET books_closed_through = {closed_through}, updated_at = now()
             WHERE id = {workspace_id}"
        )
        .update()
        .await?;

        let log_id = str::uuid();
        let meta = json!({
            "previous_closed_through": current.map(|d| d.to_string()),
            "new_closed_through": closed_through.to_string(),
        });
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({log_id}, {workspace_id}, {actor_user_id}, 'period.closed', 'workspace', {workspace_id}, {meta})"
        )
        .insert()
        .await?;

        PeriodClosed {
            workspace_id,
            books_closed_through: closed_through.to_string(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(closed_through)
    }

    /// Reopens books by moving `books_closed_through` backward (or clearing to `None`) with a required reason.
    pub async fn reopen_period(
        workspace_id: Uuid,
        new_closed_through: Option<Date>,
        reason: &str,
        actor_user_id: i64,
    ) -> laravel::Result<Option<Date>> {
        assert_operational_write_allowed(workspace_id).await?;
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(laravel::Error::msg("A reason is required to reopen a closed period"));
        }

        let current: Option<Date> = db::query!(
            "SELECT books_closed_through
             FROM workspaces
             WHERE id = {workspace_id}
             FOR UPDATE"
        )
        .scalar()
        .await?
        .flatten();

        let Some(prev) = current else {
            return Err(laravel::Error::msg("No period is currently closed"));
        };

        if let Some(target) = new_closed_through
            && target >= prev
        {
            return Err(laravel::Error::msg(format!(
                "Reopen target {target} must be earlier than current closed date {prev}"
            )));
        }

        db::query!(
            "UPDATE workspaces
             SET books_closed_through = {new_closed_through}, updated_at = now()
             WHERE id = {workspace_id}"
        )
        .update()
        .await?;

        let log_id = str::uuid();
        let meta = json!({
            "previous_closed_through": prev.to_string(),
            "new_closed_through": new_closed_through.map(|d| d.to_string()),
            "reason": reason,
        });
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({log_id}, {workspace_id}, {actor_user_id}, 'period.reopened', 'workspace', {workspace_id}, {meta})"
        )
        .insert()
        .await?;

        PeriodReopened {
            workspace_id,
            books_closed_through: new_closed_through.map(|d| d.to_string()),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(new_closed_through)
    }
}
