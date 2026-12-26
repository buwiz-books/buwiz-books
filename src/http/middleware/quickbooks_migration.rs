use laravel::http::{Next, Request, Response, middleware};

use crate::http::handlers::workspaces::current_workspace;
use crate::migration;

/// While the server doesn't offer the move from QuickBooks, a workspace that already has a batch can only read it and
/// end its trial.
#[middleware]
pub async fn require_quickbooks_migration(request: Request, next: Next) -> laravel::Result<Response> {
    let reads_or_abandons = request.method().is_safe() || request.uri().path().ends_with("/migration/trial/abandon");
    let workspace_id = current_workspace(&request)?.workspace.id;
    if !migration::is_enabled() && !(reads_or_abandons && migration::can_open(workspace_id).await?) {
        laravel::abort!(404, migration::NOT_AVAILABLE);
    }
    Ok(next.run(request).await)
}
