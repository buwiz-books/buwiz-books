use laravel::http::{Next, Request, Response, middleware};

use crate::assistant;

#[middleware]
pub async fn require_open_chat(request: Request, next: Next) -> laravel::Result<Response> {
    if !assistant::chat_is_open() {
        laravel::abort!(404, assistant::CHAT_CLOSED);
    }
    Ok(next.run(request).await)
}
