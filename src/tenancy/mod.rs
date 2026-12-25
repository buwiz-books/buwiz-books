use std::future::Future;

use laravel::db;
use laravel::str::Uuid;

use crate::models::{Workspace, WorkspaceMember, WorkspaceRole};

#[derive(Debug, Clone)]
pub struct WorkspaceContext {
    pub workspace_id: Uuid,
    pub user_id: Option<i64>,
    pub role: WorkspaceRole,
}

#[derive(Debug, Clone)]
pub struct CurrentWorkspace {
    pub workspace: Workspace,
    pub member: WorkspaceMember,
    pub role: WorkspaceRole,
}

/// Fails when the `DATABASE_URL` login is a superuser or has `BYPASSRLS`, because PostgreSQL
/// then skips the workspace policies for any query outside a workspace context.
pub async fn require_rls_login() -> laravel::Result<()> {
    let skips_rls = db::query!("SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname = session_user")
        .scalar::<bool>()
        .await?
        .unwrap_or(true);
    if skips_rls {
        return Err(laravel::Error::msg(
            "The DATABASE_URL login is a superuser or has BYPASSRLS. In production, use a login without either, \
             as the README describes under \"Configure PostgreSQL with strict RLS\".",
        ));
    }
    Ok(())
}

/// Runs `f` inside a PostgreSQL transaction under the non-owner `app_runtime` role
/// with transaction-scoped (`is_local = true`) RLS context variables set.
///
/// Fails when a context is already open. Code that runs inside one calls an `_in_context` function instead.
pub async fn with_workspace_context<T, F, Fut>(
    workspace_id: Uuid,
    user_id: Option<i64>,
    role: WorkspaceRole,
    f: F,
) -> laravel::Result<T>
where
    F: FnOnce(WorkspaceContext) -> Fut,
    Fut: Future<Output = laravel::Result<T>>,
{
    let ws_id_str = workspace_id.to_string();
    let user_id_str = user_id.map(|id| id.to_string()).unwrap_or_default();
    let role_str = role.as_str().to_string();

    db::transaction(async move |tx| {
        let context_is_open = db::query!(
            tx,
            "SELECT NULLIF(current_setting('app.current_workspace_id', true), '') IS NOT NULL"
        )
        .scalar::<bool>()
        .await?
        .unwrap_or(false);
        if context_is_open {
            return Err(laravel::Error::msg(
                "A workspace context is already open. Call the _in_context variant.",
            ));
        }

        db::query!(tx, "SET LOCAL ROLE app_runtime").statement().await?;

        db::query!(tx, "SELECT set_config('app.current_workspace_id', {ws_id_str}, true)")
            .statement()
            .await?;

        db::query!(tx, "SELECT set_config('app.current_user_id', {user_id_str}, true)")
            .statement()
            .await?;

        db::query!(tx, "SELECT set_config('app.current_user_role', {role_str}, true)")
            .statement()
            .await?;

        let result = f(WorkspaceContext {
            workspace_id,
            user_id,
            role,
        })
        .await;

        // Explicitly restore role and clear GUCs on success so nested transactions
        // (including savepoint-wrapped tests) never leak tenant context or app_runtime.
        if result.is_ok() {
            // Deferred constraint triggers must validate while the tenant role and GUCs
            // are still active; teardown before commit otherwise makes RLS hide the rows they validate.
            // Restore their initially-deferred mode afterward so nested transactions do not leak immediate checks.
            db::query!(
                tx,
                "DO $$
                 DECLARE
                     deferred_constraint_names TEXT;
                 BEGIN
                     SELECT string_agg(format('%I.%I', nspname, conname), ',')
                       INTO deferred_constraint_names
                       FROM pg_constraint
                       JOIN pg_namespace ON pg_namespace.oid = pg_constraint.connamespace
                      WHERE condeferrable AND condeferred;
                     IF deferred_constraint_names IS NOT NULL THEN
                         EXECUTE 'SET CONSTRAINTS ' || deferred_constraint_names || ' IMMEDIATE';
                         EXECUTE 'SET CONSTRAINTS ' || deferred_constraint_names || ' DEFERRED';
                     END IF;
                 END
                 $$"
            )
            .statement()
            .await?;
            db::query!(tx, "SELECT set_config('app.current_workspace_id', '', true)")
                .statement()
                .await?;
            db::query!(tx, "SELECT set_config('app.current_user_id', '', true)")
                .statement()
                .await?;
            db::query!(tx, "SELECT set_config('app.current_user_role', '', true)")
                .statement()
                .await?;
            db::query!(tx, "RESET ROLE").statement().await?;
        }

        result
    })
    .await
}

const ASSISTANT_READONLY_MAX_TIMEOUT_MS: u32 = 3_000;

/// Runs a strictly read-only assistant dataset query inside a rolled-back transaction
/// (or savepoint in test transactions) under `app_assistant_readonly` with
/// `transaction_read_only = on`, bounded timeouts/memory, `search_path = assistant_ro`,
/// and transaction-scoped RLS GUCs.
pub async fn with_assistant_readonly_context<T, F, Fut>(
    workspace_id: Uuid,
    user_id: i64,
    role: WorkspaceRole,
    statement_timeout_ms: u32,
    f: F,
) -> laravel::Result<T>
where
    F: FnOnce(WorkspaceContext) -> Fut,
    Fut: Future<Output = laravel::Result<T>>,
{
    if !role.can_draft_journals() {
        laravel::abort!(403, "Assistant read-only dataset is not available for this role");
    }

    let ws_id_str = workspace_id.to_string();
    let user_id_str = user_id.to_string();
    let role_str = role.as_str().to_string();
    let timeout_str = format!("{}ms", statement_timeout_ms.clamp(1, ASSISTANT_READONLY_MAX_TIMEOUT_MS));

    let mut tx = db::begin().await?;
    let outcome = tx
        .scope(async move |tx| {
            db::query!(tx, "SELECT set_config('app.current_workspace_id', {ws_id_str}, true)")
                .statement()
                .await?;
            db::query!(tx, "SELECT set_config('app.current_user_id', {user_id_str}, true)")
                .statement()
                .await?;
            db::query!(tx, "SELECT set_config('app.current_user_role', {role_str}, true)")
                .statement()
                .await?;
            let live_role: Option<String> = db::query!(
                tx,
                "SELECT role FROM public.workspace_members WHERE workspace_id = {workspace_id} AND user_id = {user_id} FOR SHARE"
            )
            .scalar()
            .await?;
            if live_role.as_deref() != Some(role.as_str()) {
                laravel::abort!(403, "Workspace membership is no longer valid for this role");
            }
            db::query!(tx, "SET LOCAL transaction_read_only = on")
                .statement()
                .await?;
            db::query!(tx, "SELECT set_config('statement_timeout', {timeout_str}, true)")
                .statement()
                .await?;
            db::query!(tx, "SET LOCAL lock_timeout = '500ms'").statement().await?;
            db::query!(tx, "SET LOCAL work_mem = '8MB'").statement().await?;
            db::query!(tx, "SET LOCAL search_path = assistant_ro")
                .statement()
                .await?;
            db::query!(tx, "SET LOCAL ROLE app_assistant_readonly")
                .statement()
                .await?;

            f(WorkspaceContext {
                workspace_id,
                user_id: Some(user_id),
                role,
            })
            .await
        })
        .await;

    let rollback = tx.rollback().await;
    match outcome {
        Ok(value) => {
            rollback?;
            Ok(value)
        }
        Err(err) => {
            let _ = rollback;
            Err(err)
        }
    }
}

/// Runs `f` in a transaction that isn't limited to one workspace, for work such as finding or creating a workspace,
/// checking an invitation or an API token, and scheduled sweeps.
///
/// Every query in `f` uses the `admin` connection when `ADMIN_DATABASE_URL` names a login of its own, and the default
/// connection otherwise. Tests rely on the default connection to see the rows of their `refresh_database()` transaction.
///
/// Don't call this inside [`with_workspace_context`]. On the `admin` connection, `f` can't see what that transaction
/// has changed, and it waits forever for a row that the transaction has locked.
pub async fn with_admin_context<T, F, Fut>(f: F) -> laravel::Result<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = laravel::Result<T>>,
{
    // `db::transaction` picks its connection when it's called, so it has to be called inside `using_connection`.
    // It's boxed because callers nest this future so deep that it would overflow a thread's stack.
    let transaction = Box::pin(async move { db::transaction(async move |_tx| f().await).await });

    if laravel::config().database.connections.contains_key("admin") {
        db::using_connection("admin", transaction).await
    } else {
        transaction.await
    }
}
