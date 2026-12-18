use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response};
use serde::Serialize;
use serde_json::json;

use super::workspaces::current_workspace;
use crate::assistant::tmp::{Operation, books_registry, needs_approval};
use crate::models::{User, WorkspacePolicy};

#[derive(Serialize)]
struct OperationPreview<'a> {
    #[serde(flatten)]
    operation: &'a Operation,
    requires_approval: bool,
}

impl<'a> From<&'a Operation> for OperationPreview<'a> {
    fn from(operation: &'a Operation) -> Self {
        Self {
            operation,
            requires_approval: needs_approval(operation),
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

    let operations: Vec<_> = books_registry()
        .previews_for_role(current.role)
        .map(OperationPreview::from)
        .collect();
    Ok(Json(json!({
        "version": 1,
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
