use laravel::auth::{Authenticate, RedirectIfAuthenticated, RequirePassword};
use laravel::http::middleware::{Throttle, Timeout};
use laravel::http::{Next, middleware};
use laravel::prelude::*;
use laravel::rate_limit::Limit;

use crate::http::handlers::{
    account_activity, accounts, acts, ai_connection_tests, ai_connections, ai_defaults, ai_model_verifications,
    ai_models, ai_settings, ai_switches, ai_task_overrides, all_businesses, auth, business_rules,
    email_verification_codes, email_verifications, ingestion, invitations, language, ledger_batch, ledger_transfer,
    manifest, migration_bank_staging, migration_batches, migration_cutover, migration_imports,
    migration_initial_commit, migration_journal_history, migration_mappings, migration_parallel_run,
    migration_reference_data, migration_remediation, migration_verification, password_confirmations, password_links,
    passwords, periods, phones, proposals, reconciliation_cancellations, reconciliations, recovery_codes, reference,
    reports, rule_feedback, shops, statement_extractions, statement_proof_pages, today, transactions, two_factor,
    two_factor_challenges, two_factor_setups, webhooks, welcome, workspaces,
};
use crate::http::middleware::{
    enforce_json_content_contract, normalize_machine_action_json, require_open_chat, require_person_of_page,
    require_quickbooks_migration, require_verified_email, resolve_workspace,
};

/// Outside the web group, because a phone asks for it without cookies, and each such request would start a session.
pub fn without_session(route: &mut Router) {
    route.get("/manifest.webmanifest", manifest::show);
}

pub fn routes(route: &mut Router) {
    route.get("/", welcome::show);

    route
        .middleware(normalize_machine_action_json)
        .middleware(RedirectIfAuthenticated)
        .middleware(enforce_json_content_contract)
        .group(|route| {
            route.get("/login", auth::show_login);
            route
                .post("/login", auth::login)
                .middleware(throttle_by_network(10, "auth-login"));
            route.get("/login/otp", auth::show_login_code);
            route
                .post("/login/otp", auth::request_otp)
                .middleware(throttle_by_network(5, "auth-otp-request"));
            route
                .post("/login/otp/verify", auth::verify_otp)
                .middleware(throttle_by_network(10, "auth-otp-verify"));
            route.get("/two-factor-challenge", two_factor_challenges::create);
            route
                .post("/two-factor-challenge", two_factor_challenges::store)
                .middleware(throttle_by_network(10, "auth-two-factor"));
            route.get("/register", auth::show_register);
            route
                .post("/register", auth::register)
                .middleware(throttle_by_network(10, "auth-register"));
        });
    route
        .post("/logout", auth::logout)
        .middleware(normalize_machine_action_json)
        .middleware(enforce_json_content_contract);

    route
        .prefix("/auth")
        .middleware(normalize_machine_action_json)
        .middleware(enforce_json_content_contract)
        .group(|route| {
            route
                .post("/register", auth::register)
                .middleware(throttle_by_network(10, "auth-register"));
            route
                .post("/login", auth::login)
                .middleware(throttle_by_network(10, "auth-login"));
            route.post("/logout", auth::logout);
            route
                .post("/otp/request", auth::request_otp)
                .middleware(throttle_by_network(5, "auth-otp-request"));
            route
                .post("/otp/verify", auth::verify_otp)
                .middleware(throttle_by_network(10, "auth-otp-verify"));
            route.get("/me", auth::me).middleware(Authenticate);
        });

    route
        .middleware(normalize_machine_action_json)
        .middleware(enforce_json_content_contract)
        .group(|route| {
            route.get("/forgot-password", password_links::create);
            route
                .post("/forgot-password", password_links::store)
                .middleware(throttle_by_network(5, "auth-password-link"));
            route.get("/reset-password/{token}", passwords::edit);
            route
                .post("/reset-password", passwords::update)
                .middleware(throttle_by_network(10, "auth-password"));
        });

    route.get("/invitations/{token}", invitations::show);
    route
        .post("/invitations/{token}/accept", invitations::accept)
        .middleware(normalize_machine_action_json)
        .middleware(Authenticate)
        .middleware(require_verified_email)
        .middleware(enforce_json_content_contract);

    route
        .middleware(normalize_machine_action_json)
        .middleware(Authenticate)
        .middleware(enforce_json_content_contract)
        .group(|route| {
            route.get("/home", auth::home);
            route
                .get("/today", all_businesses::index)
                .middleware(require_person_of_page);
            route
                .get("/today/at-hand", all_businesses::at_hand)
                .middleware(require_person_of_page);
            route.get("/verify-email", email_verifications::create);
            route
                .post("/verify-email", email_verifications::store)
                .middleware(Throttle::per_minute(10).bucket("email-verification"));
            route.post("/verify-email/code", email_verification_codes::store);
            route.get("/confirm-password", password_confirmations::create);
            route
                .post("/confirm-password", password_confirmations::store)
                .middleware(
                    Throttle::per_minute(5)
                        .and(Limit::per_day(30))
                        .bucket("confirm-password"),
                );
            route.get("/account", language::show);
            route.patch("/account/language", language::update);
            route
                .prefix("/account/phones")
                .middleware(require_person_of_page)
                .middleware(Throttle::per_minute(20).bucket("phones"))
                .group(|route| {
                    route.post("/", phones::store);
                    route.post("/this", phones::this_phone);
                    route.delete("/{id}", phones::destroy);
                    route.post("/{id}/try", phones::knock);
                });
            // Without a confirmed address, whoever signed up with it could lock its owner out.
            route
                .prefix("/account/two-factor")
                .middleware(require_verified_email)
                .middleware(RequirePassword::within(15.minutes()))
                .group(|route| {
                    route.get("/", two_factor::show);
                    route.post("/", two_factor::store);
                    route.patch("/", two_factor::update);
                    route.delete("/", two_factor::destroy);
                    route.delete("/setup", two_factor_setups::destroy);
                    route.post("/recovery-codes", recovery_codes::store);
                });
            route.get("/workspaces", workspaces::index);
            route
                .get("/workspaces/create", workspaces::create)
                .middleware(require_verified_email);
            route
                .post("/workspaces", workspaces::store)
                .middleware(require_verified_email)
                .middleware(Throttle::per_hour(20).bucket("workspaces"));
        });

    route
        .prefix("/w/{slug}")
        .middleware(normalize_machine_action_json)
        .middleware(Authenticate)
        .middleware(require_person_of_page)
        .middleware(resolve_workspace)
        .middleware(enforce_json_content_contract)
        .group(|route| {
            route.post("/act", acts::store);
            route.get("/today", today::show);
            route.get("/shop", shops::show);
        });

    route
        .prefix("/w/{slug}")
        .middleware(normalize_machine_action_json)
        .middleware(Authenticate)
        .middleware(resolve_workspace)
        .middleware(enforce_json_content_contract)
        .group(|route| {
            route.get("/", workspaces::show);
            route.get("/settings", workspaces::settings);
            route.patch("/settings", workspaces::update_settings);
            route.get("/ai", ai_settings::show);
            route.prefix("/assistant").group(assistant_routes);
            route.patch("/ai", ai_settings::update);
            route.post("/ai/connections", ai_connections::store);
            route.patch("/ai/connections/{id}", ai_connections::update);
            route.delete("/ai/connections/{id}", ai_connections::destroy);
            route
                .post("/ai/connections/{id}/test", ai_connection_tests::store)
                .middleware(Timeout::after(2.minutes()));
            route.post("/ai/models", ai_models::store);
            route.patch("/ai/models/{id}", ai_models::update);
            route.delete("/ai/models/{id}", ai_models::destroy);
            route
                .post("/ai/models/{id}/verifications", ai_model_verifications::store)
                .middleware(Timeout::after(2.minutes()));
            route.put("/ai/defaults/{capability}", ai_defaults::update);
            route.put("/ai/tasks/{task}", ai_task_overrides::update);
            route.put("/ai/switches/{switch}", ai_switches::update);
            route.get("/members", workspaces::members_index);
            route.patch("/members/{member_id}", workspaces::members_update_role);
            route.delete("/members/{member_id}", workspaces::members_destroy);
            route
                .post("/invitations", invitations::store)
                .middleware(require_verified_email)
                .middleware(Throttle::per_hour(20).and(Limit::per_day(100)).bucket("invitations"));
            route.delete("/invitations/{invitation_id}", invitations::destroy);

            route.get("/review", proposals::approval_center_page);
            route.get("/review/transactions", ingestion::review_transactions_page);
            route.get("/rules", business_rules::index);
            route.get("/rules/new", business_rules::create);
            route.get("/rules/{id}/edit", business_rules::edit);
            route.post("/rules/scans", crate::http::handlers::rule_scans::store);
            route.post("/rules", business_rules::store);
            route.post("/rules/simulations", business_rules::store_simulation);
            route.get("/rules/simulations/{id}", business_rules::show_simulation);
            route.get("/rules/{id}", business_rules::show);
            route.post("/rules/{id}/revisions", business_rules::store_revision);
            route.post("/rules/{id}/transitions", business_rules::store_transition);
            route.get("/proposals", proposals::index);
            route.get("/proposals/{id}", proposals::show);
            route.post("/proposals/{id}/approve", proposals::approve);
            route.post("/proposals/{id}/reject", rule_feedback::reject_proposal);
            route
                .post("/ingestion/uploads", ingestion::store_upload)
                .middleware(Throttle::per_minute(20).bucket("ingestion-upload"))
                .middleware(laravel::http::middleware::LimitBody::megabytes(25))
                .middleware(Timeout::after(2.minutes()));
            route.middleware(require_quickbooks_migration).group(migration_routes);
            route
                .post("/ingestion/bank-import-commits", ingestion::store_bank_import_commit)
                .middleware(Timeout::after(2.minutes()));
            route.post(
                "/ingestion/reconciliation-commits",
                ingestion::store_reconciliation_commit,
            );
            route.get("/ingestion/envelopes", ingestion::envelopes_index);
            route.get("/ingestion/envelopes/{id}", ingestion::envelopes_show);
            route.delete("/ingestion/envelopes/{id}", ingestion::envelopes_destroy);
            route.post(
                "/ingestion/envelopes/{id}/financial-account",
                ingestion::envelopes_update_financial_account,
            );
            route.get("/ingestion/items", ingestion::items_index);
            route.get("/ingestion/items/{id}", ingestion::items_show);
            route.get("/ingestion/items/{id}/feedback", rule_feedback::item_feedback);
            route.get("/rule-feedback-groups/{group_key}", rule_feedback::feedback_group);
            route.post(
                "/ingestion/items/{id}/manual-correction",
                rule_feedback::manual_correction,
            );
            route.post("/ingestion/items/{id}/not-this", rule_feedback::not_this);
            route.get("/ingestion/artifacts/{id}/bytes", ingestion::artifact_bytes);
            route.get("/ingestion/compatibility", ingestion::compatibility_show);
            route.post("/ingestion/compatibility/mode", ingestion::compatibility_update_mode);

            // Core accounting engine (Phase 2) & Ledger Parity (Phases 1-2)
            route.get("/transactions", transactions::index);
            route.get("/transactions/export.csv", ledger_transfer::export_csv);
            route.post("/transactions/financial-package", ledger_transfer::financial_package);
            route.post(
                "/transactions/import/bank/validate",
                ledger_transfer::bank_import_validate,
            );
            route
                .post("/transactions/import/bank/commit", ledger_transfer::bank_import_commit)
                .middleware(Timeout::after(2.minutes()));
            route
                .post(
                    "/transactions/import/journals/validate",
                    ledger_transfer::journal_import_validate,
                )
                .middleware(Timeout::after(2.minutes()));
            route
                .post(
                    "/transactions/import/journals/commit",
                    ledger_transfer::journal_import_commit,
                )
                .middleware(Timeout::after(2.minutes()));
            route.get("/transactions/grouped/{account_id}", transactions::grouped_page);
            route.get("/transactions/create", transactions::create);
            route.get("/transactions/new", transactions::create);
            route.post("/transactions/batch", transactions::batch);
            route
                .patch("/transactions/batch", ledger_batch::batch_update)
                .middleware(Timeout::after(2.minutes()));
            route
                .delete("/transactions/batch", ledger_batch::batch_delete)
                .middleware(Timeout::after(2.minutes()));
            route.post("/transactions/match/preview", ledger_batch::match_preview);
            route.post("/transactions/match", ledger_batch::match_confirm);
            route.post("/transactions", transactions::store);
            route.get("/transactions/{id}", transactions::show);
            route.put("/transactions/{id}", transactions::update);
            route.delete("/transactions/{id}", transactions::destroy);
            route.post("/transactions/{id}/post", transactions::post);
            route.post("/transactions/{id}/void", transactions::void);
            route.post("/transactions/{id}/amend", transactions::amend);

            route.get("/accounts", accounts::index);
            route.get("/accounts/presets", accounts::presets_index);
            route.post("/accounts/presets/preview", accounts::presets_preview);
            route.post("/accounts/presets/apply", accounts::presets_apply);
            route.post("/accounts/import", accounts::import);
            route.get("/accounts/category/{id}", account_activity::show);
            route.get("/accounts/{id}/comments", account_activity::comments_index);
            route.post("/accounts/{id}/comments", account_activity::comments_store);
            route.delete(
                "/accounts/{id}/comments/{comment_id}",
                account_activity::comments_destroy,
            );
            route.post("/accounts", accounts::store);
            route.put("/accounts/{id}", accounts::update);
            route.put("/accounts/{id}/active", accounts::active_update);
            route.delete("/accounts/{id}", accounts::destroy);

            route.get("/category-mappings", accounts::mappings_index);
            route.put("/category-mappings", accounts::mappings_update_many);
            route.put("/category-mappings/{id}", accounts::mappings_update);

            route.post("/periods/close", periods::close);
            route.post("/periods/reopen", periods::reopen);

            route.get("/reference", reference::page);
            route.get("/parties", reference::parties_index);
            route.post("/parties", reference::parties_store);
            route.get("/dimensions", reference::dimensions_index);
            route.post("/dimensions", reference::dimensions_store);
            route.get("/exchange-rates", reference::exchange_rates_index);
            route.post("/exchange-rates", reference::exchange_rates_store);

            // Financial accounts & Bank Reconciliation (Phase 3)
            route.get("/financial-accounts", reconciliations::financial_accounts_index);
            route.post("/financial-accounts", reconciliations::financial_accounts_store);
            route.put("/financial-accounts/{id}", reconciliations::financial_accounts_update);

            route.get("/reconciliations", reconciliations::index);
            route.post("/reconciliations", reconciliations::store);
            route
                .post("/reconciliations/smart-upload", reconciliations::smart_upload)
                .middleware(Throttle::per_minute(20).bucket("smart-upload"))
                .middleware(laravel::http::middleware::LimitBody::megabytes(22))
                .middleware(Timeout::after(2.minutes()));
            route.get("/reconciliations/extractions/{id}", statement_extractions::show);
            route.get("/reconciliations/{id}", reconciliations::show);
            route.patch("/reconciliations/{id}", reconciliations::update);
            route.post("/reconciliations/{id}/auto-match", reconciliations::auto_match);
            route.get(
                "/reconciliations/{id}/statement-pages/{page}",
                reconciliations::statement_page,
            );
            route.get(
                "/reconciliations/{id}/proof-pages/{page_id}",
                statement_proof_pages::show,
            );
            route.get(
                "/reconciliations/{id}/statement-document",
                reconciliations::statement_document,
            );
            route
                .post(
                    "/reconciliations/{id}/statement-document",
                    reconciliations::upload_statement_document,
                )
                .middleware(laravel::http::middleware::LimitBody::megabytes(22));
            route.delete(
                "/reconciliations/{id}/statement-document",
                reconciliations::remove_statement_document,
            );
            route.get("/reconciliations/{id}/comments", reconciliations::comments_index);
            route.post("/reconciliations/{id}/comments", reconciliations::comments_store);
            route.delete(
                "/reconciliations/{id}/comments/{comment_id}",
                reconciliations::comments_destroy,
            );
            route.post(
                "/reconciliations/{id}/statement-lines",
                reconciliations::add_statement_lines,
            );
            route.post(
                "/reconciliations/{id}/statement-lines/{line_id}/match",
                reconciliations::match_line,
            );
            route.delete(
                "/reconciliations/{id}/statement-lines/{line_id}/match",
                reconciliations::unmatch_line,
            );
            route.post(
                "/reconciliations/{id}/statement-lines/{line_id}/ignore",
                reconciliations::ignore_line,
            );
            route.post("/reconciliations/{id}/finalize", reconciliations::finalize);
            route.post("/reconciliations/{id}/reopen", reconciliations::reopen);
            route.post("/reconciliations/{id}/cancel", reconciliation_cancellations::store);

            // Core financial reports & buwiz-forms tax summary (Phase 3)
            route.get("/financials", reports::financials);
            route.get("/reports/trial-balance", reports::trial_balance);
            route.get("/reports/profit-and-loss", reports::profit_and_loss);
            route.get("/reports/balance-sheet", reports::balance_sheet);
            route.get("/reports/general-ledger", reports::general_ledger);
            route.get("/reports/cash-flow", reports::cash_flow);
            route.get("/reports/tax-summary", reports::tax_summary);

            // Outbound webhooks & workspace API tokens (Phase 3)
            route.get("/webhooks", webhooks::index);
            route.post("/webhooks", webhooks::store);
            route.patch("/webhooks/{id}", webhooks::update);
            route.delete("/webhooks/{id}", webhooks::destroy);
            route.get("/webhooks/{id}/deliveries", webhooks::deliveries);
            route.post("/webhooks/{id}/deliveries/{delivery_id}/replay", webhooks::replay);

            route.get("/api-tokens", webhooks::tokens_index);
            route.post("/api-tokens", webhooks::tokens_store);
            route.delete("/api-tokens/{id}", webhooks::tokens_revoke);
        });
}

/// Counts everyone on a network together, signed in or not, because one person can open many accounts.
#[middleware]
async fn throttle_by_network(
    request: Request,
    next: Next,
    per_minute: u32,
    bucket: &'static str,
) -> laravel::Result<Response> {
    Throttle::per_minute(per_minute)
        .bucket(bucket)
        .by(request.ip_network().to_string())
        .handle(request, next)
        .await
}

/// The review list of the overview and the approval of a bank match have their addresses here too. They work
/// without the chat.
fn assistant_routes(route: &mut Router) {
    route.get("/exceptions", crate::http::handlers::assistant_exceptions::index);
    route.post(
        "/reconciliation-match-preview",
        crate::http::handlers::assistant_reconciliation_preview::store,
    );
    route.post(
        "/reconciliation-match-preview/{review_id}/approve",
        crate::http::handlers::assistant_reconciliation_preview::approve,
    );
    route.post(
        "/reconciliation-match-receipts/{receipt_id}/unmatch-preview",
        crate::http::handlers::assistant_reconciliation_preview::unmatch_preview,
    );
    route.post(
        "/reconciliation-unmatch/{review_id}/approve",
        crate::http::handlers::assistant_reconciliation_preview::approve_unmatch,
    );
    route.middleware(require_open_chat).group(chat_routes);
}

fn chat_routes(route: &mut Router) {
    route.get("/operations", crate::http::handlers::assistant_operations::index);
    route.post("/messages", crate::http::handlers::assistant::store);
    route.get("/threads", crate::http::handlers::assistant_threads::index);
    route.post("/threads", crate::http::handlers::assistant_threads::store);
    route.get("/threads/{thread_id}", crate::http::handlers::assistant_threads::show);
    route.patch("/threads/{thread_id}", crate::http::handlers::assistant_threads::update);
    route.delete(
        "/threads/{thread_id}",
        crate::http::handlers::assistant_threads::destroy,
    );
    route.get("/memories", crate::http::handlers::assistant_memories::index);
    route.post("/memories/propose", crate::http::handlers::assistant_memories::propose);
    route.post("/memories/approve", crate::http::handlers::assistant_memories::approve);
    route.post("/memories/dismiss", crate::http::handlers::assistant_memories::dismiss);
    route.patch(
        "/memories/{memory_id}",
        crate::http::handlers::assistant_memories::update,
    );
    route.delete(
        "/memories/{memory_id}",
        crate::http::handlers::assistant_memories::destroy,
    );
    route.post(
        "/draft-journal-preview",
        crate::http::handlers::assistant_draft_preview::store,
    );
    route.post(
        "/draft-journal-preview/{review_id}/approve",
        crate::http::handlers::assistant_draft_preview::approve,
    );
    route.post(
        "/draft-journal-receipts/{receipt_id}/discard-preview",
        crate::http::handlers::assistant_draft_preview::discard_preview,
    );
    route.post(
        "/draft-journal-discard/{review_id}/approve",
        crate::http::handlers::assistant_draft_preview::approve_discard,
    );
    route.get("/runs", crate::http::handlers::assistant_runs::index);
    route.post("/runs", crate::http::handlers::assistant_runs::store);
    route.get("/runs/{run_id}", crate::http::handlers::assistant_runs::show);
    route.post("/runs/{run_id}/cancel", crate::http::handlers::assistant_runs::cancel);
    route.post("/tokens", crate::http::handlers::assistant_tokens::store);
    route.post("/tokens/resolve", crate::http::handlers::assistant_tokens::resolve);
}

fn migration_routes(route: &mut Router) {
    route.get("/migration", migration_batches::page);
    route.get("/migration/batches", migration_batches::index);
    route.get(
        "/migration/target-snapshots/{target_type}/{target_id}",
        migration_batches::target_snapshot,
    );
    route
        .post("/migration/imports", migration_imports::store)
        .middleware(laravel::http::middleware::LimitBody::megabytes(35));
    route.post("/migration/trial/abandon", migration_imports::abandon_trial);
    route.get("/migration/batches/{batch_id}", migration_batches::show);
    route
        .get("/migration/batches/{batch_id}/mappings", migration_mappings::index)
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/mapping-proposals",
            migration_mappings::store_proposals,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/mappings/{mapping_id}/signoff",
            migration_mappings::store_signoff,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/initial-commit",
            migration_initial_commit::store,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/reference-data-application",
            migration_reference_data::store,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/journal-history-commit",
            migration_journal_history::store,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/bank-transaction-staging",
            migration_bank_staging::store,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/pre-commit-validation",
            migration_verification::store_pre_commit,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/post-commit-verification",
            migration_verification::store_post_commit,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/corrective-remediation",
            migration_remediation::store,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/corrective-remediation-commit",
            migration_remediation::store_commit,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/corrective-remediation-cancellation",
            migration_remediation::store_cancellation,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/terminal-remediation-rejection",
            migration_remediation::store_terminal_rejection,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/remediated-post-commit-verification",
            migration_remediation::store_remediated_verification,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/final-cutover-verification",
            migration_verification::store_final_cutover,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post("/migration/cutover", migration_cutover::store_cutover)
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/final-archive-import",
            migration_cutover::store_final_archive_import,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(35));
    route
        .post(
            "/migration/batches/{batch_id}/final-archive-supersession",
            migration_cutover::store_final_archive_supersession,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(35));
    route
        .post(
            "/migration/batches/{batch_id}/cutover-attestations",
            migration_cutover::store_attestation,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/exceptions/{exception_id}/resolutions",
            migration_cutover::store_exception_resolution,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/cutover-commit",
            migration_cutover::store_commit,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/parallel-run-activation",
            migration_parallel_run::store_activation,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route
        .post(
            "/migration/batches/{batch_id}/delta-refresh-imports",
            migration_parallel_run::store_delta_import,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(35));
    route
        .post(
            "/migration/delta-refresh-batches/{batch_id}/parallel-comparisons",
            migration_parallel_run::store_comparison,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
    route.get(
        "/migration/batches/{batch_id}/parallel-comparisons",
        migration_parallel_run::index_comparisons,
    );
    route.get(
        "/migration/delta-refresh-batches/{batch_id}/parallel-comparisons",
        migration_parallel_run::index_comparisons,
    );
    route.get(
        "/migration/parallel-comparisons/{comparison_id}",
        migration_parallel_run::show_comparison,
    );
    route.get(
        "/migration/batches/{batch_id}/initial-commit-preview",
        migration_initial_commit::preview,
    );
    route.get(
        "/migration/batches/{batch_id}/verification-reports",
        migration_verification::index,
    );
    route.get(
        "/migration/verification-reports/{report_id}",
        migration_verification::show,
    );
    route
        .post(
            "/migration/verification-reports/{report_id}/acceptances",
            migration_verification::store_acceptance,
        )
        .middleware(laravel::http::middleware::LimitBody::megabytes(1));
}
