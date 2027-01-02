mod content_negotiation;
mod handle_inertia_requests;
mod known_browser;
mod open_chat;
mod person_of_page;
mod quickbooks_migration;
mod set_language;
mod verified_email;
pub mod workspace;

use laravel::http::{Next, middleware};
use laravel::prelude::*;

pub use content_negotiation::{enforce_json_content_contract, normalize_machine_action_json};
pub use handle_inertia_requests::HandleInertiaRequests;
pub use known_browser::remember_known_browser;
pub(crate) use known_browser::{known_mark, renew_known_mark};
pub use open_chat::require_open_chat;
pub use person_of_page::require_person_of_page;
pub use quickbooks_migration::require_quickbooks_migration;
pub use set_language::set_request_language;
pub use verified_email::require_verified_email;
pub use workspace::resolve_workspace;

#[middleware]
pub async fn example_middleware(request: Request, next: Next) -> Response {
    next.run(request).await
}
