use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "DO $$
         BEGIN
             IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_assistant_view_owner') THEN
                 CREATE ROLE app_assistant_view_owner NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS;
             END IF;
             IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_assistant_readonly') THEN
                 CREATE ROLE app_assistant_readonly NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS;
             END IF;
         EXCEPTION
             WHEN duplicate_object OR unique_violation THEN NULL;
         END $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "DO $$
         BEGIN
             IF NOT (SELECT rolsuper FROM pg_roles WHERE rolname = current_user) THEN
                 IF NOT (
                     pg_has_role(current_user, 'app_assistant_view_owner', 'SET')
                     AND pg_has_role(current_user, 'app_assistant_view_owner', 'USAGE')
                 ) THEN
                     BEGIN
                         EXECUTE format(
                             'GRANT app_assistant_view_owner TO %I WITH SET TRUE, INHERIT TRUE',
                             current_user
                         );
                     EXCEPTION
                         WHEN insufficient_privilege THEN
                             RAISE EXCEPTION
                                 'The migration login needs a role. Run as a superuser: GRANT app_assistant_view_owner TO % WITH SET TRUE, INHERIT TRUE;',
                                 quote_ident(current_user)
                                 USING ERRCODE = 'insufficient_privilege';
                     END;
                 END IF;
                 IF NOT (
                     pg_has_role(current_user, 'app_assistant_readonly', 'SET')
                     AND pg_has_role(current_user, 'app_assistant_readonly', 'USAGE')
                 ) THEN
                     BEGIN
                         EXECUTE format(
                             'GRANT app_assistant_readonly TO %I WITH SET TRUE, INHERIT TRUE',
                             current_user
                         );
                     EXCEPTION
                         WHEN insufficient_privilege THEN NULL;
                     END;
                 END IF;
             END IF;
         END $$"
    )
    .statement()
    .await?;

    db::query!(tx, "GRANT USAGE ON SCHEMA public TO app_assistant_view_owner")
        .statement()
        .await?;

    db::query!(
        tx,
        "GRANT EXECUTE ON FUNCTION public.current_workspace_id() TO app_assistant_view_owner"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT (id, workspace_id, account_number, name, account_type, normal_balance, currency_code, is_active)
         ON public.accounts TO app_assistant_view_owner"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT (id, workspace_id, dimension_type, code, name, is_active)
         ON public.dimensions TO app_assistant_view_owner"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT (
             id, workspace_id, entry_number, entry_date, transaction_type, status,
             currency_code, reverses_journal_id, reversed_by_journal_id, replaces_journal_id, posted_at
         )
         ON public.journal_headers TO app_assistant_view_owner"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT (
             id, workspace_id, journal_header_id, line_number, account_id,
             debit, credit, currency_code, exchange_rate, foreign_debit, foreign_credit,
             dimension_id, location_dimension_id
         )
         ON public.journal_lines TO app_assistant_view_owner"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE POLICY assistant_ro_select_accounts ON public.accounts
         FOR SELECT TO app_assistant_view_owner
         USING (workspace_id = public.current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE POLICY assistant_ro_select_dimensions ON public.dimensions
         FOR SELECT TO app_assistant_view_owner
         USING (workspace_id = public.current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE POLICY assistant_ro_select_journal_headers ON public.journal_headers
         FOR SELECT TO app_assistant_view_owner
         USING (workspace_id = public.current_workspace_id() AND status = 'posted')"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE POLICY assistant_ro_select_journal_lines ON public.journal_lines
         FOR SELECT TO app_assistant_view_owner
         USING (workspace_id = public.current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE SCHEMA IF NOT EXISTS assistant_ro AUTHORIZATION app_assistant_view_owner"
    )
    .statement()
    .await?;

    db::query!(tx, "REVOKE ALL ON SCHEMA assistant_ro FROM PUBLIC")
        .statement()
        .await?;

    db::query!(tx, "GRANT USAGE ON SCHEMA assistant_ro TO app_assistant_readonly")
        .statement()
        .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE VIEW assistant_ro.posted_ledger_lines
         WITH (security_barrier = true) AS
         SELECT
             jl.id AS journal_line_id,
             jl.journal_header_id,
             jh.entry_number,
             jh.entry_date,
             jh.transaction_type,
             jh.currency_code AS header_currency_code,
             jh.reverses_journal_id,
             jh.reversed_by_journal_id,
             jh.replaces_journal_id,
             jh.posted_at,
             jl.line_number,
             jl.account_id,
             a.account_number,
             a.name AS account_name,
             a.account_type,
             a.normal_balance,
             jl.debit,
             jl.credit,
             jl.currency_code AS line_currency_code,
             jl.exchange_rate,
             jl.foreign_debit,
             jl.foreign_credit,
             jl.dimension_id,
             d.dimension_type,
             d.code AS dimension_code,
             d.name AS dimension_name,
             jl.location_dimension_id,
             ld.code AS location_dimension_code,
             ld.name AS location_dimension_name
         FROM public.journal_lines jl
         INNER JOIN public.journal_headers jh
             ON jh.id = jl.journal_header_id
            AND jh.workspace_id = jl.workspace_id
         INNER JOIN public.accounts a
             ON a.id = jl.account_id
            AND a.workspace_id = jl.workspace_id
         LEFT JOIN public.dimensions d
             ON d.id = jl.dimension_id
            AND d.workspace_id = jl.workspace_id
         LEFT JOIN public.dimensions ld
             ON ld.id = jl.location_dimension_id
            AND ld.workspace_id = jl.workspace_id
         WHERE jh.status = 'posted'"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER VIEW assistant_ro.posted_ledger_lines OWNER TO app_assistant_view_owner"
    )
    .statement()
    .await?;

    db::query!(tx, "REVOKE ALL ON assistant_ro.posted_ledger_lines FROM PUBLIC")
        .statement()
        .await?;

    db::query!(
        tx,
        "GRANT SELECT ON assistant_ro.posted_ledger_lines TO app_assistant_readonly"
    )
    .statement()
    .await?;

    Ok(())
}
