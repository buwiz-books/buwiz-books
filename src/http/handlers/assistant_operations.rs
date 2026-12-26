use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response};
use serde::Serialize;
use serde_json::json;

use super::workspaces::current_workspace;
use crate::assistant::periods::Calendar;
use crate::assistant::tmp::{Operation, OperationPolicy, TokenKind, books_registry, needs_approval};
use crate::migration;
use crate::models::{User, WorkspacePolicy};

#[derive(Serialize)]
struct OperationPreview<'a> {
    #[serde(flatten)]
    operation: &'a Operation,
    requires_approval: bool,
    controls: serde_json::Map<String, serde_json::Value>,
}

impl<'a> From<&'a Operation> for OperationPreview<'a> {
    fn from(operation: &'a Operation) -> Self {
        Self {
            operation,
            requires_approval: needs_approval(operation),
            controls: operation.parameters.iter().map(|p|{
                let control=match p.kind{
                    TokenKind::Period=>"period",
                    TokenKind::Boolean|TokenKind::Enum=>"choice",
                    TokenKind::View=>"view",
                    _=>"search",
                };
                let mut config=json!({"control":control,"min":u8::from(p.required),"max":1,"repeatable":false});
                if p.kind==TokenKind::Period{
                    config["period"]=json!({"modes":["month","quarter","date","ranges"],"max_ranges":operation.limits.max_ranges,"max_days":operation.limits.max_days});
                }
                (p.name.clone(),config)
            }).collect(),
        }
    }
}

pub async fn index(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;
    if request.uri().query() == Some("version=2") {
        user.authorize(WorkspacePolicy::view, &current.workspace).await?;
        return Ok(super::assistant::private_json(json!({
            "version":2,
            "operations":crate::assistant::activity::catalog(current.role)
        })));
    }

    let operations: Vec<_> = books_registry()
        .fillable_for_role(current.role)
        .filter(|op| op.policy != OperationPolicy::ManageMigration || migration::is_enabled())
        .map(OperationPreview::from)
        .collect();
    Ok(Json(json!({
        "version": 1,
        "calendar":Calendar::for_workspace(&current.workspace),
        "operations": operations,
    }))
    .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::tmp::{Approval, Risk};

    #[test]
    fn high_risk_read_exposes_effective_approval_not_just_the_recommendation() {
        let mut op = books_registry().all()[0].clone();
        op.risk = Risk::High;
        op.approval = Approval::Recommended;
        let preview = json!(OperationPreview::from(&op));
        assert_eq!(preview["approval"], "recommended");
        assert_eq!(preview["requires_approval"], true);
    }
}
