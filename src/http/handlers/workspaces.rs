use laravel::auth::{Auth, Authorizable};
use laravel::db;
use laravel::http::{IntoResponse, Json, Redirect, Request, Response, StatusCode};
use laravel::inertia::{Inertia, props};
use laravel::prelude::{Params, Query};
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use laravel::validation::{Sometimes, ValidRequest, Validate, invalid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounting::{
    AccountService, COUNTRY_CODES, CoaPreset, PHILIPPINES, ReportService, apply_coa_preset, date_in_timezone, full_tin,
    is_valid_timezone, normalize_country, normalize_currency, seed_preset_tax_codes,
};
use crate::http::json::{is_inertia, saved, wants_inertia_or_html};
use crate::knock::forget_messages_to;
use crate::lock_order::{lock_financial_account_scopes, lock_shops};
use crate::migration;
use crate::migration::write_authority::assert_operational_write_allowed;
use crate::models::{User, Workspace, WorkspaceMember, WorkspacePolicy, WorkspaceRole};
use crate::sign_up;
use crate::tenancy::{CurrentWorkspace, with_admin_context, with_workspace_context};
use crate::webhooks::{WebhookService, WorkspaceApiTokenService};

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct CreateWorkspaceInput {
    #[validate(required, max_length(120))]
    pub name: String,
    #[serde(default)]
    #[validate(max_length(48))]
    pub slug: Option<String>,
    #[serde(default)]
    pub functional_currency: Option<String>,
    #[serde(default)]
    pub country_code: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub coa_preset: Option<String>,
    #[serde(default)]
    pub blank_for_migration: bool,
    #[serde(default)]
    pub is_practice: bool,
}

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct UpdateMemberRoleInput {
    #[validate(required)]
    pub role: String,
}

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct UpdateWorkspaceSettingsInput {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub fiscal_year_start_month: Option<i16>,
    #[serde(default)]
    pub functional_currency: Option<String>,
    #[serde(default)]
    pub country_code: Option<String>,
    #[serde(default)]
    pub tax_id: Sometimes<Option<String>>,
}

#[laravel::query]
pub struct SettingsPageQuery {
    #[serde(default)]
    pub tab: Option<String>,
}

#[derive(Serialize, laravel::db::FromRow)]
struct UserWorkspaceSummary {
    id: Uuid,
    name: String,
    slug: String,
    functional_currency: String,
    country_code: Option<String>,
    timezone: String,
    role: String,
}

#[derive(Serialize, laravel::db::FromRow)]
struct MemberSummary {
    id: Uuid,
    user_id: i64,
    name: String,
    email: String,
    role: String,
}

pub async fn index(auth: Auth<User>) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };

    let user_id = user.id as i64;
    let workspaces: Vec<UserWorkspaceSummary> = with_admin_context(async move || {
        db::query!(
            "SELECT w.id, w.name, w.slug, w.functional_currency, w.country_code, w.timezone, wm.role
             FROM workspaces w
             INNER JOIN workspace_members wm ON wm.workspace_id = w.id
             WHERE wm.user_id = {user_id}
             ORDER BY w.created_at ASC, wm.created_at ASC, wm.id ASC"
        )
        .select_as()
        .await
    })
    .await?;

    Ok(Json(json!({ "workspaces": workspaces })))
}

pub async fn store(auth: Auth<User>, input: ValidRequest<CreateWorkspaceInput>) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let is_inertia = input.request().headers().contains_key("x-inertia");
    if !sign_up::may_create_workspace(&user) {
        laravel::abort!(403, "Only the people who run this server can create a workspace");
    }

    let chosen_country: Option<String> = match input.country_code.as_deref() {
        Some(raw) => match normalize_country(raw) {
            Ok(code) => Some(code),
            Err(err) => invalid!(country_code => err),
        },
        None => None,
    };
    let is_abroad = chosen_country.as_deref().is_some_and(|code| code != PHILIPPINES);
    if is_abroad && input.functional_currency.is_none() {
        invalid!(functional_currency => "Choose the currency of the business");
    }
    let currency = match normalize_currency(input.functional_currency.as_deref().unwrap_or("PHP")) {
        Ok(code) => code,
        Err(err) => invalid!(functional_currency => err.to_string()),
    };
    let timezone = input
        .timezone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(if is_abroad { "UTC" } else { "Asia/Manila" })
        .to_string();
    if !is_valid_timezone(&timezone) {
        invalid!(timezone => format!("Invalid IANA timezone: {timezone}"));
    }

    let slug = input
        .slug
        .as_deref()
        .map(slugify)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| slugify(&input.name));

    if slug.is_empty() {
        invalid!(slug => "Workspace slug could not be derived from name");
    }

    let blank_for_migration = input.blank_for_migration;
    if blank_for_migration && !migration::is_enabled() {
        invalid!(blank_for_migration => migration::NOT_AVAILABLE);
    }
    let chosen_preset = match input.coa_preset.as_deref().map(str::parse::<CoaPreset>) {
        Some(Ok(preset)) if !blank_for_migration => Some(preset),
        Some(Err(err)) if !blank_for_migration => invalid!(coa_preset => err),
        _ => None,
    };
    let wants_philippine_accounts = chosen_preset.is_some_and(CoaPreset::is_philippine);
    let country =
        chosen_country.or_else(|| (currency == "PHP" || wants_philippine_accounts).then(|| PHILIPPINES.to_string()));
    let is_philippine = country.as_deref() == Some(PHILIPPINES);
    if wants_philippine_accounts && !is_philippine {
        invalid!(coa_preset => "This chart of accounts is only for a business in the Philippines");
    }
    let preset = (!blank_for_migration).then(|| {
        chosen_preset.unwrap_or(if is_philippine {
            CoaPreset::PhilippinesSmb
        } else {
            CoaPreset::GeneralSmallBusiness
        })
    });

    let ws_id = str::uuid();
    let member_id = str::uuid();
    let user_id = user.id as i64;
    let name = input.name.trim().to_string();
    let is_practice = input.is_practice;

    let workspace_res: laravel::Result<Workspace> = with_admin_context(async move || {
        let ws: Workspace = db::query!(
            "INSERT INTO workspaces (
                 id, name, slug, functional_currency, country_code, timezone, is_practice, created_by
             )
             VALUES ({ws_id}, {name}, {slug}, {currency}, {country}, {timezone}, {is_practice}, {user_id})
             RETURNING id, name, slug, functional_currency, country_code, timezone, fiscal_year_start_month,
                       coa_preset, tax_id, is_practice, books_closed_through, created_by, created_at, updated_at"
        )
        .insert_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to create workspace"))?;

        // Each test runs in one transaction, where now() never changes, and the order of joining counts.
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role, created_at)
             VALUES ({member_id}, {ws_id}, {user_id}, 'owner', clock_timestamp())"
        )
        .insert()
        .await?;

        if let Some(preset) = preset {
            apply_coa_preset(ws_id, &ws.functional_currency, preset).await?;
            seed_preset_tax_codes(ws_id, preset).await?;
        }

        Ok(ws)
    })
    .await;

    let workspace = match workspace_res {
        Ok(ws) => ws,
        Err(err) if db::is_unique_violation(&err) => {
            invalid!(slug => "A workspace with this slug already exists");
        }
        Err(err) => return Err(err),
    };

    if is_inertia {
        let location = format!("/w/{}", workspace.slug);
        return Ok((StatusCode::SEE_OTHER, [(laravel::http::header::LOCATION, location)]).into_response());
    }

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "workspace": workspace,
            "role": WorkspaceRole::Owner,
        })),
    )
        .into_response())
}

pub async fn create(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Response> {
    let Some(_user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    Ok(inertia
        .render(
            "Workspaces/Create",
            props! {
                countryCodes => COUNTRY_CODES,
                offersMigration => migration::is_enabled(),
                defaultCurrency => "PHP",
                defaultTimezone => "Asia/Manila",
            },
        )
        .into_response())
}

pub fn shared_workspace_props(current: &CurrentWorkspace) -> (Value, Value) {
    let workspace = json!({
        "id": current.workspace.id,
        "name": current.workspace.name,
        "slug": current.workspace.slug,
        "functional_currency": current.workspace.functional_currency,
        "country_code": current.workspace.country_code,
        "timezone": current.workspace.timezone,
        "fiscal_year_start_month": current.workspace.fiscal_year_start_month,
        "role": current.role,
        "is_practice": current.workspace.is_practice,
        "closed_through": current.workspace.books_closed_through,
        "has_accounts": true,
    });
    let realtime = json!({
        "channel": format!("private-workspaces.{}", current.workspace.id),
        "transport": "reverb",
    });
    (workspace, realtime)
}

pub async fn show(inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let current = current_workspace(&request)?;
    let ws_id = current.workspace.id;
    let user_id = Some(current.member.user_id);
    let role = current.role;
    let is_inertia = wants_inertia_or_html(&request);
    let today = date_in_timezone(Timestamp::now(), &current.workspace.timezone);

    let (account_count, summary) = with_workspace_context(ws_id, user_id, role, async move |_ctx| {
        let count = db::query!("SELECT COUNT(*) FROM accounts")
            .scalar::<i64>()
            .await?
            .unwrap_or(0);
        let summary = ReportService::dashboard_summary(ws_id, today).await?;
        Ok((count, summary))
    })
    .await?;

    if is_inertia {
        let (ws_prop, rt_prop) = shared_workspace_props(&current);
        return Ok(inertia
            .render(
                "Dashboard/Index",
                props! {
                    workspace => ws_prop,
                    realtime => rt_prop,
                    summary => summary,
                },
            )
            .into_response());
    }

    Ok(Json(json!({
        "workspace": current.workspace,
        "role": current.role,
        "account_count": account_count,
        "summary": summary,
    }))
    .into_response())
}

pub async fn settings(
    auth: Auth<User>,
    inertia: Inertia,
    Query(q): Query<SettingsPageQuery>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let is_inertia = wants_inertia_or_html(&request);
    let can_manage = current.role.can_manage_settings();
    let initial_tab = match q.tab.as_deref() {
        Some("members") => "members",
        Some("mappings") => "mappings",
        Some("webhooks") if can_manage => "webhooks",
        Some("tokens") if can_manage => "tokens",
        Some("ai") if can_manage => "ai",
        _ => "general",
    };

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;

    #[derive(db::FromRow)]
    struct SettingsMemberRow {
        id: Uuid,
        user_id: i64,
        name: String,
        email: String,
        role: String,
        created_at: Timestamp,
    }

    #[derive(db::FromRow)]
    struct SettingsInvitationRow {
        id: Uuid,
        email: String,
        role: String,
        is_expired: bool,
        accepted_at: Option<Timestamp>,
        revoked_at: Option<Timestamp>,
        expires_at: Timestamp,
        created_at: Timestamp,
        invited_by: Option<i64>,
        invited_by_name: Option<String>,
    }

    #[derive(db::FromRow)]
    struct SettingsMappingRow {
        id: Uuid,
        mapping_type: String,
        source_key: String,
        account_id: Uuid,
        account_name: String,
        account_number: String,
        bir_income_category: Option<String>,
        vat_classification: Option<String>,
        is_vat_exempt: bool,
        default_atc_code: Option<String>,
    }

    let (has_posted, members, invitations, mappings, accounts, webhooks, api_tokens) =
        with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
            let has_posted: bool = db::query!(
                "SELECT EXISTS(
                     SELECT 1 FROM journal_headers
                     WHERE workspace_id = {ws_id} AND status = 'posted'
                 )"
            )
            .scalar::<bool>()
            .await?
            .unwrap_or(false);

            let members: Vec<SettingsMemberRow> = db::query!(
                "SELECT wm.id, wm.user_id, u.name, u.email, wm.role, wm.created_at
                 FROM workspace_members wm
                 INNER JOIN users u ON u.id = wm.user_id
                 WHERE wm.workspace_id = {ws_id}
                 ORDER BY wm.created_at ASC"
            )
            .select_as()
            .await?;

            let invitations: Vec<SettingsInvitationRow> = if can_manage {
                db::query!(
                    "SELECT wi.id, wi.email, wi.role, (wi.expires_at <= now()) AS is_expired,
                            wi.accepted_at, wi.revoked_at, wi.expires_at, wi.created_at,
                            wi.invited_by, u.name AS invited_by_name
                     FROM workspace_invitations wi
                     LEFT JOIN users u ON u.id = wi.invited_by
                     WHERE wi.workspace_id = {ws_id}
                     ORDER BY wi.created_at DESC"
                )
                .select_as()
                .await?
            } else {
                Vec::new()
            };

            let mappings: Vec<SettingsMappingRow> = db::query!(
                "SELECT cm.id, cm.mapping_type, cm.source_key, cm.account_id,
                        a.name AS account_name, a.account_number,
                        a.bir_income_category, a.vat_classification,
                        a.is_vat_exempt, a.default_atc_code
                 FROM category_mappings cm
                 INNER JOIN accounts a ON a.id = cm.account_id
                 WHERE cm.workspace_id = {ws_id}
                 ORDER BY cm.mapping_type ASC, cm.source_key ASC"
            )
            .select_as()
            .await?;

            let accounts = AccountService::list(ws_id).await?;
            let webhooks = if can_manage {
                WebhookService::list_endpoints(ws_id).await?
            } else {
                Vec::new()
            };
            let api_tokens = if can_manage {
                WorkspaceApiTokenService::list(ws_id).await?
            } else {
                Vec::new()
            };

            Ok((
                has_posted,
                members,
                invitations,
                mappings,
                accounts,
                webhooks,
                api_tokens,
            ))
        })
        .await?;

    let member_items: Vec<Value> = members
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id,
                "user_id": m.user_id.to_string(),
                "name": m.name,
                "email": m.email,
                "role": m.role,
                "joined_at": m.created_at.to_string(),
            })
        })
        .collect();

    let invitation_items: Vec<Value> = invitations
        .into_iter()
        .map(|i| {
            let status = if i.revoked_at.is_some() {
                "revoked"
            } else if i.accepted_at.is_some() {
                "accepted"
            } else if i.is_expired {
                "expired"
            } else {
                "pending"
            };
            json!({
                "id": i.id,
                "email": i.email,
                "role": i.role,
                "status": status,
                "expires_at": i.expires_at.to_string(),
                "created_at": i.created_at.to_string(),
                "invited_by": i.invited_by.map(|id| id.to_string()),
                "invited_by_name": i.invited_by_name,
            })
        })
        .collect();

    let mapping_items: Vec<Value> = mappings
        .into_iter()
        .map(|m| {
            let full_key = format!("{}.{}", m.mapping_type, m.source_key);
            json!({
                "id": m.id,
                "mapping_key": full_key,
                "label": m.source_key.replace('_', " "),
                "description": format!("{} mapping for {}", m.mapping_type, m.source_key),
                "account_id": m.account_id,
                "account_name": m.account_name,
                "account_number": m.account_number,
                "bir_income_category": m.bir_income_category,
                "vat_classification": m.vat_classification,
                "is_vat_exempt": m.is_vat_exempt,
                "default_atc_code": m.default_atc_code,
            })
        })
        .collect();

    let account_options: Vec<Value> = accounts
        .into_iter()
        .map(|a| {
            json!({
                "id": a.id,
                "account_number": a.account_number,
                "name": a.name,
                "account_type": a.account_type,
                "subtype": a.subtype,
            })
        })
        .collect();

    let webhook_items: Vec<Value> = webhooks
        .into_iter()
        .map(|w| {
            json!({
                "id": w.id,
                "url": w.url,
                "description": w.description,
                "events": w.events,
                "is_active": w.is_active,
                "secret_preview": format!("••••{}", w.secret_last4),
                "created_by": w.created_by,
                "created_by_name": w.created_by_name,
                "created_at": w.created_at.to_string(),
            })
        })
        .collect();

    let api_token_items: Vec<Value> = api_tokens
        .into_iter()
        .map(|t| {
            json!({
                "id": t.id,
                "workspace_id": t.workspace_id,
                "name": t.name,
                "token_last4": t.token_last4,
                "scopes": t.scopes,
                "last_used_at": t.last_used_at.map(|ts| ts.to_string()),
                "expires_at": t.expires_at.map(|ts| ts.to_string()),
                "revoked_at": t.revoked_at.map(|ts| ts.to_string()),
                "created_by": t.created_by,
                "created_by_name": t.created_by_name,
                "created_at": t.created_at.to_string(),
            })
        })
        .collect();

    let fiscal_year_start_month = current.workspace.fiscal_year_start_month;
    let tax_id = current.workspace.tax_id.clone();

    if is_inertia {
        let (ws_prop, rt_prop) = shared_workspace_props(&current);
        return Ok(inertia
            .render(
                "Workspaces/Settings",
                props! {
                    workspace => ws_prop,
                    realtime => rt_prop,
                    initialTab => initial_tab,
                    hasPostedJournals => has_posted,
                    fiscalYearStartMonth => fiscal_year_start_month,
                    taxId => tax_id,
                    countryCodes => COUNTRY_CODES,
                    members => member_items,
                    invitations => invitation_items,
                    categoryMappings => mapping_items,
                    accounts => account_options,
                    webhooks => webhook_items,
                    apiTokens => api_token_items,
                },
            )
            .into_response());
    }

    Ok(Json(json!({
        "initialTab": initial_tab,
        "hasPostedJournals": has_posted,
        "fiscalYearStartMonth": fiscal_year_start_month,
        "taxId": tax_id,
        "members": member_items,
        "invitations": invitation_items,
        "categoryMappings": mapping_items,
        "accounts": account_options,
        "webhooks": webhook_items,
        "apiTokens": api_token_items,
    }))
    .into_response())
}

/// Locks the financial accounts of a workspace. Take this before the workspace row, see `lock_order`.
async fn lock_financial_accounts(ws_id: Uuid) -> laravel::Result<()> {
    let ids: Vec<Uuid> = db::query!("SELECT id FROM financial_accounts WHERE workspace_id = {ws_id}")
        .select_as()
        .await?;
    lock_financial_account_scopes(ws_id, ids).await?;
    db::query!("SELECT id FROM financial_accounts WHERE workspace_id = {ws_id} ORDER BY id FOR UPDATE")
        .statement()
        .await?;
    Ok(())
}

async fn has_bank_lines(ws_id: Uuid, currency: &str) -> laravel::Result<bool> {
    let found: Option<bool> = db::query!(
        "SELECT EXISTS (
             SELECT 1 FROM ingestion_items
             WHERE workspace_id = {ws_id} AND currency_code = {currency}
               AND ingestion_state NOT IN ('superseded', 'removed')
         )"
    )
    .scalar()
    .await?;
    Ok(found == Some(true))
}

async fn has_reconciliation(ws_id: Uuid, currency: &str) -> laravel::Result<bool> {
    let found: Option<bool> = db::query!(
        "SELECT EXISTS (
             SELECT 1 FROM reconciliations rec
             INNER JOIN financial_accounts fa ON fa.id = rec.financial_account_id AND fa.workspace_id = rec.workspace_id
             WHERE rec.workspace_id = {ws_id} AND rec.status <> 'cancelled' AND fa.currency_code = {currency}
         )"
    )
    .scalar()
    .await?;
    Ok(found == Some(true))
}

pub async fn update_settings(
    auth: Auth<User>,
    input: ValidRequest<UpdateWorkspaceSettingsInput>,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let is_inertia = input.request().headers().contains_key("x-inertia");
    let current = current_workspace(input.request())?;
    user.authorize(WorkspacePolicy::manage_settings, &current.workspace)
        .await?;

    let next_name: Option<String> = match input.name.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 160 {
                laravel::abort!(422, "Workspace name must be between 1 and 160 characters");
            }
            Some(trimmed.to_string())
        }
        None => None,
    };

    let next_timezone: Option<String> = match input.timezone.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if !is_valid_timezone(trimmed) {
                laravel::abort!(422, "Invalid IANA timezone: {trimmed}");
            }
            Some(trimmed.to_string())
        }
        None => None,
    };

    let next_fiscal_year_start_month: Option<i16> = match input.fiscal_year_start_month {
        Some(month) => {
            if !(1..=12).contains(&month) {
                laravel::abort!(422, "fiscal_year_start_month must be between 1 and 12");
            }
            Some(month)
        }
        None => None,
    };

    let next_currency: Option<String> = match input.functional_currency.as_deref() {
        Some(raw) => match normalize_currency(raw) {
            Ok(code) => Some(code),
            Err(err) => laravel::abort!(422, "{err}"),
        },
        None => None,
    };

    let next_country: Option<String> = match input.country_code.as_deref() {
        Some(raw) => match normalize_country(raw) {
            Ok(code) => Some(code),
            Err(err) => laravel::abort!(422, "{err}"),
        },
        None => None,
    };

    let next_tax_id: Option<String> = match &input.tax_id {
        Sometimes::Missing => None,
        Sometimes::Present(None) => Some(String::new()),
        Sometimes::Present(Some(raw)) if full_tin(raw).is_some() => Some(raw.trim().to_string()),
        Sometimes::Present(Some(_)) => {
            laravel::abort!(
                422,
                "Enter the TIN with a branch code of 3 to 5 digits, for example 123-456-789-00000"
            );
        }
    };

    let ws_id = current.workspace.id;
    let actor_id = Some(user.id as i64);
    let role = current.role;
    let moves_currency = next_currency
        .as_ref()
        .is_some_and(|next| *next != current.workspace.functional_currency);

    let res: laravel::Result<Workspace> = with_workspace_context(ws_id, actor_id, role, async move |_ctx| {
        if next_currency.is_some() || next_timezone.is_some() || next_fiscal_year_start_month.is_some() {
            assert_operational_write_allowed(ws_id).await?;
        }
        if moves_currency {
            lock_financial_accounts(ws_id).await?;
        }
        let current_currency: String =
            db::query!("SELECT functional_currency FROM workspaces WHERE id = {ws_id} FOR UPDATE")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;

        if let Some(ref requested_currency) = next_currency
            && requested_currency != &current_currency
        {
            let has_journals: bool = db::query!(
                "SELECT EXISTS(
                         SELECT 1 FROM journal_headers WHERE workspace_id = {ws_id}
                     )"
            )
            .scalar::<bool>()
            .await?
            .unwrap_or(false);
            if has_journals {
                return Err(laravel::Error::msg(
                    "Functional currency cannot be changed after journal entries exist",
                ));
            }
            if has_bank_lines(ws_id, &current_currency).await? {
                return Err(laravel::Error::msg(format!(
                    "Functional currency cannot be changed while bank lines in {current_currency} are staged or imported"
                )));
            }
            if has_reconciliation(ws_id, &current_currency).await? {
                return Err(laravel::Error::msg(format!(
                    "Functional currency cannot be changed while a bank account in {current_currency} has a reconciliation"
                )));
            }
            db::query!(
                "UPDATE financial_accounts
                 SET currency_code = {requested_currency}, updated_at = now()
                 WHERE workspace_id = {ws_id} AND currency_code = {current_currency}"
            )
            .update()
            .await?;
            db::query!(
                "UPDATE accounts
                 SET currency_code = {requested_currency}, updated_at = now()
                 WHERE workspace_id = {ws_id} AND currency_code = {current_currency}"
            )
            .update()
            .await?;
        }

        db::query!(
            "UPDATE workspaces
                 SET name = COALESCE({next_name}, name),
                     timezone = COALESCE({next_timezone}, timezone),
                     fiscal_year_start_month = COALESCE({next_fiscal_year_start_month}, fiscal_year_start_month),
                     functional_currency = COALESCE({next_currency}, functional_currency),
                     country_code = COALESCE({next_country}, country_code),
                     tax_id = NULLIF(COALESCE({next_tax_id}, tax_id), ''),
                     updated_at = now()
                 WHERE id = {ws_id}
                 RETURNING id, name, slug, functional_currency, country_code, timezone, fiscal_year_start_month,
                           coa_preset, tax_id, is_practice, books_closed_through, created_by, created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Workspace not found"))
    })
    .await;

    let updated = match res {
        Ok(ws) => ws,
        Err(err) => {
            let msg = err.to_string();
            if msg.contains("Functional currency cannot be changed") {
                laravel::abort!(422, "{msg}");
            }
            return Err(err);
        }
    };

    if is_inertia {
        let location = format!("/w/{}/settings", updated.slug);
        return Ok((StatusCode::SEE_OTHER, [(laravel::http::header::LOCATION, location)]).into_response());
    }

    Ok(Json(json!({ "workspace": updated })).into_response())
}

pub async fn members_index(request: Request) -> laravel::Result<Json<Value>> {
    let current = current_workspace(&request)?;
    let ws_id = current.workspace.id;
    let user_id = Some(current.member.user_id);
    let role = current.role;

    let members: Vec<MemberSummary> = with_workspace_context(ws_id, user_id, role, async move |_ctx| {
        db::query!(
            "SELECT wm.id, wm.user_id, u.name, u.email, wm.role
                 FROM workspace_members wm
                 INNER JOIN users u ON u.id = wm.user_id
                 ORDER BY wm.created_at ASC"
        )
        .select_as()
        .await
    })
    .await?;

    Ok(Json(json!({ "members": members })))
}

pub async fn members_update_role(
    auth: Auth<User>,
    Params((_slug, member_id)): Params<(String, Uuid)>,
    input: ValidRequest<UpdateMemberRoleInput>,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(input.request())?;
    let is_inertia = is_inertia(input.request());
    user.authorize(WorkspacePolicy::manage_members, &current.workspace)
        .await?;

    let Ok(target_role) = input.role.parse::<WorkspaceRole>() else {
        laravel::abort!(422, "Invalid workspace role");
    };

    let ws_id = current.workspace.id;
    let actor_user_id = user.id as i64;
    let actor_role = current.role;

    let target_member: Option<WorkspaceMember> =
        with_workspace_context(ws_id, Some(actor_user_id), actor_role, async move |_ctx| {
            db::query!(
                "SELECT id, workspace_id, user_id, role, created_at, updated_at
                 FROM workspace_members
                 WHERE id = {member_id}"
            )
            .select_one_as()
            .await
        })
        .await?;

    let Some(target_member) = target_member else {
        laravel::abort!(404, "Member not found");
    };

    let existing_role = target_member.parsed_role()?;
    if existing_role == WorkspaceRole::Owner || target_role == WorkspaceRole::Owner {
        user.authorize(WorkspacePolicy::manage_owners, &current.workspace)
            .await?;
    }

    let role_str = target_role.as_str().to_string();
    let updated: WorkspaceMember = with_workspace_context(ws_id, Some(actor_user_id), actor_role, async move |_ctx| {
        if existing_role == WorkspaceRole::Owner && target_role != WorkspaceRole::Owner {
            WorkspaceMember::ensure_not_last_owner(ws_id, member_id).await?;
        }

        db::query!(
            "WITH changed AS (
                 SELECT id, user_id, role
                 FROM workspace_members
                 WHERE id = {member_id} AND role <> {role_str}
                 FOR UPDATE
             )
             INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             SELECT gen_random_uuid(), {ws_id}, {actor_user_id}, 'member.role_changed', 'workspace_member', id,
                    jsonb_build_object('user_id', user_id, 'from', role, 'to', {role_str}::text)
             FROM changed"
        )
        .insert()
        .await?;
        let updated: WorkspaceMember = db::query!(
            "UPDATE workspace_members
                 SET role = {role_str}, updated_at = now()
                 WHERE id = {member_id}
                 RETURNING id, workspace_id, user_id, role, created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Member not found"))?;

        revoke_invitations(ws_id, updated.user_id, Some(target_role), actor_user_id).await?;
        if !target_role.can_manage_webhooks() {
            WorkspaceApiTokenService::revoke_all_by(ws_id, updated.user_id, actor_user_id).await?;
            WebhookService::pause_all_by(ws_id, updated.user_id, actor_user_id).await?;
        }

        crate::events::MemberUpdated {
            workspace_id: ws_id,
            member_user_id: updated.user_id,
            action: "role_updated".into(),
            role: Some(updated.role.clone()),
            occurred_at: crate::events::now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(updated)
    })
    .await?;

    Ok(saved(is_inertia, Redirect::back(), Json(json!({ "member": updated }))))
}

pub async fn members_destroy(
    auth: Auth<User>,
    Params((_slug, member_id)): Params<(String, Uuid)>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    let is_inertia = is_inertia(&request);
    user.authorize(WorkspacePolicy::manage_members, &current.workspace)
        .await?;

    let ws_id = current.workspace.id;
    let actor_user_id = user.id as i64;
    let actor_role = current.role;

    let target_member: Option<WorkspaceMember> =
        with_workspace_context(ws_id, Some(actor_user_id), actor_role, async move |_ctx| {
            db::query!(
                "SELECT id, workspace_id, user_id, role, created_at, updated_at
                 FROM workspace_members
                 WHERE id = {member_id}"
            )
            .select_one_as()
            .await
        })
        .await?;

    let Some(target_member) = target_member else {
        laravel::abort!(404, "Member not found");
    };

    let existing_role = target_member.parsed_role()?;
    if existing_role == WorkspaceRole::Owner {
        user.authorize(WorkspacePolicy::manage_owners, &current.workspace)
            .await?;
    }

    with_workspace_context(ws_id, Some(actor_user_id), actor_role, async move |_ctx| {
        if existing_role == WorkspaceRole::Owner {
            WorkspaceMember::ensure_not_last_owner(ws_id, member_id).await?;
        }

        let removed_user_id = target_member.user_id;
        db::query!(
            "WITH removed AS (
                 DELETE FROM workspace_members WHERE id = {member_id} RETURNING id, user_id, role
             )
             INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             SELECT gen_random_uuid(), {ws_id}, {actor_user_id}, 'member.removed', 'workspace_member', id,
                    jsonb_build_object('user_id', user_id, 'role', role)
             FROM removed"
        )
        .insert()
        .await?;

        revoke_invitations(ws_id, removed_user_id, None, actor_user_id).await?;
        WorkspaceApiTokenService::revoke_all_by(ws_id, removed_user_id, actor_user_id).await?;
        WebhookService::pause_all_by(ws_id, removed_user_id, actor_user_id).await?;
        stop_asking_at_closing_time(ws_id, removed_user_id).await?;
        forget_messages_to(ws_id, removed_user_id).await?;

        crate::events::MemberUpdated {
            workspace_id: ws_id,
            member_user_id: removed_user_id,
            action: "removed".into(),
            role: None,
            occurred_at: crate::events::now_iso8601(),
        }
        .dispatch()
        .await?;
        Ok(())
    })
    .await?;

    Ok(saved(is_inertia, Redirect::back(), Json(json!({ "deleted": true }))))
}

/// The shops that asked this person at closing time ask nobody. A shop that is saved at the same moment is either saved
/// first and changed here, or sees that the person is gone.
async fn stop_asking_at_closing_time(ws_id: Uuid, member_user_id: i64) -> laravel::Result<()> {
    lock_shops(ws_id).await?;
    db::query!(
        "UPDATE shops SET asks_user_id = NULL, updated_at = now()
         WHERE workspace_id = {ws_id} AND asks_user_id = {member_user_id}"
    )
    .update()
    .await?;
    Ok(())
}

/// Revokes the open invitations that a member could not send in their new role. Without a role, they were removed: then
/// an invitation to them could bring them back too.
async fn revoke_invitations(
    ws_id: Uuid,
    member_user_id: i64,
    new_role: Option<WorkspaceRole>,
    actor_user_id: i64,
) -> laravel::Result<()> {
    let is_removed = new_role.is_none();
    let can_invite = new_role.is_some_and(WorkspaceRole::can_manage_members);
    let can_invite_owners = new_role.is_some_and(WorkspaceRole::can_manage_owners);
    db::query!(
        "WITH revoked AS (
             UPDATE workspace_invitations
             SET revoked_at = now(), updated_at = now()
             WHERE workspace_id = {ws_id}
               AND accepted_at IS NULL
               AND revoked_at IS NULL
               AND expires_at > now()
               AND ((invited_by = {member_user_id}
                     AND (NOT {can_invite} OR (role = 'owner' AND NOT {can_invite_owners})))
                    OR ({is_removed}
                        AND LOWER(email) = (SELECT LOWER(email) FROM users WHERE id = {member_user_id})))
             RETURNING id, role
         )
         INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
         SELECT gen_random_uuid(), {ws_id}, {actor_user_id}, 'invitation.revoked', 'workspace_invitation', id,
                jsonb_build_object('role', role)
         FROM revoked"
    )
    .insert()
    .await?;
    Ok(())
}

pub fn current_workspace(request: &Request) -> laravel::Result<CurrentWorkspace> {
    request
        .extension::<CurrentWorkspace>()
        .cloned()
        .ok_or_else(|| laravel::Error::msg("Workspace context missing from request"))
}

fn slugify(input: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in input.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    slug.truncate(48);
    slug.trim_end_matches('-').to_string()
}
