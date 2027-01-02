use laravel::config::app::Environment;
use laravel::db;
use laravel::inertia::{self, Props, props};
use laravel::lang;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::actions::answers;
use crate::assistant;
use crate::migration;
use crate::models::User;
use crate::sign_up;
use crate::tenancy::{CurrentWorkspace, with_admin_context};

pub struct HandleInertiaRequests;

#[derive(db::FromRow)]
struct SharedWorkspaceRow {
    id: Uuid,
    name: String,
    slug: String,
    functional_currency: String,
    country_code: Option<String>,
    timezone: String,
    fiscal_year_start_month: i16,
    role: String,
    is_practice: bool,
    books_closed_through: Option<Date>,
    has_accounts: bool,
    has_shop: bool,
}

impl inertia::Middleware for HandleInertiaRequests {
    fn version(&self) -> Option<String> {
        matches!(laravel::config().app.env, Environment::Testing).then(String::new)
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        let auth_prop = json!({
            "user": user.as_ref().map(|u| json!({
                "id": u.id.to_string(),
                "name": u.name,
                "email": u.email,
                "email_verified": u.has_verified_email(),
            })),
        });

        let workspaces_prop: Vec<Value> = if let Some(ref u) = user {
            let uid = u.id as i64;
            let rows: Vec<SharedWorkspaceRow> = with_admin_context(async move || {
                db::query!(
                    "SELECT w.id, w.name, w.slug, w.functional_currency, w.country_code, w.timezone,
                            w.fiscal_year_start_month, wm.role, w.is_practice, w.books_closed_through,
                            EXISTS(SELECT 1 FROM accounts a WHERE a.workspace_id = w.id) AS has_accounts,
                            EXISTS(SELECT 1 FROM shops s WHERE s.workspace_id = w.id AND s.closed_on IS NULL)
                                AS has_shop
                     FROM workspaces w
                     INNER JOIN workspace_members wm ON wm.workspace_id = w.id
                     WHERE wm.user_id = {uid}
                     ORDER BY w.created_at ASC, wm.created_at ASC, wm.id ASC"
                )
                .select_as()
                .await
            })
            .await?;

            rows.into_iter()
                .map(|r| {
                    json!({
                        "id": r.id,
                        "name": r.name,
                        "slug": r.slug,
                        "functional_currency": r.functional_currency,
                        "country_code": r.country_code,
                        "timezone": r.timezone,
                        "fiscal_year_start_month": r.fiscal_year_start_month,
                        "role": r.role,
                        "is_practice": r.is_practice,
                        "closed_through": r.books_closed_through,
                        "has_accounts": r.has_accounts,
                        "has_shop": r.has_shop,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        let current_ws = request.extension::<CurrentWorkspace>().cloned();
        let workspace_prop = current_ws.as_ref().map(|cw| {
            let has_accounts = workspaces_prop
                .iter()
                .find(|w| w["id"] == json!(cw.workspace.id))
                .and_then(|w| w["has_accounts"].as_bool())
                .unwrap_or(true);
            json!({
                "id": cw.workspace.id,
                "name": cw.workspace.name,
                "slug": cw.workspace.slug,
                "functional_currency": cw.workspace.functional_currency,
                "country_code": cw.workspace.country_code,
                "timezone": cw.workspace.timezone,
                "fiscal_year_start_month": cw.workspace.fiscal_year_start_month,
                "role": cw.role,
                "is_practice": cw.workspace.is_practice,
                "closed_through": cw.workspace.books_closed_through,
                "has_accounts": has_accounts,
            })
        });
        let realtime_prop = current_ws.as_ref().map(|cw| {
            json!({
                "channel": format!("private-workspaces.{}", cw.workspace.id),
                "transport": "reverb",
            })
        });

        // Workspace routes attach CurrentWorkspace below this middleware, so resolve the
        // workspace from the URL against the user's memberships instead.
        let url_workspace_id = workspace_slug_from_path(request.uri().path()).and_then(|slug| {
            workspaces_prop
                .iter()
                .find(|w| w["slug"] == slug)
                .and_then(|w| w["id"].as_str())
                .and_then(|id| id.parse::<Uuid>().ok())
        });
        let can_open_migration = match url_workspace_id {
            Some(workspace_id) => migration::can_open(workspace_id).await?,
            None => false,
        };

        let at_hand = match user.as_ref() {
            Some(user) => Some(answers::at_hand(user.id as i64).await?),
            None => None,
        };

        Ok(props! {
            name => laravel::config().app.name.clone(),
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
            locale => lang::locale(),
            locale_chosen => user.as_ref().is_some_and(|user| user.locale.is_some()),
            auth => auth_prop,
            workspaces => workspaces_prop,
            workspace => workspace_prop,
            last_workspace_id => user.as_ref().and_then(|user| user.last_workspace_id),
            realtime => realtime_prop,
            can_open_migration => can_open_migration,
            chat_open => assistant::chat_is_open(),
            sign_up_open => sign_up::is_open(),
            at_hand => at_hand,
            can_create_workspace => user.as_ref().is_some_and(sign_up::may_create_workspace),
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}

fn workspace_slug_from_path(path: &str) -> Option<&str> {
    let mut segments = path.trim_start_matches('/').split('/');
    match (segments.next(), segments.next()) {
        (Some("w"), Some(slug)) if !slug.is_empty() => Some(slug),
        _ => None,
    }
}
