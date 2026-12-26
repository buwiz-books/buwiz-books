use laravel::db::DatabaseError;
use laravel::errors::Errors;
use laravel::http::{IntoResponse, Json, Redirect, Request, Response, StatusCode, header};
use laravel::inertia::props;
use laravel::rate_limit::TooManyAttempts;
use laravel::validation::InvalidInput;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::batch_item::{SAVED_AT_THE_SAME_TIME, met_another_save, refusal_message};

pub(crate) const JSON_CONTENT_TYPE_MESSAGE: &str = "JSON request bodies require Content-Type: application/json";

pub(crate) fn media_type(request: &Request) -> Option<String> {
    request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

pub(crate) fn is_json_media_type(media_type: &str) -> bool {
    media_type == "application/json" || media_type.ends_with("+json")
}

pub(crate) fn is_form_media_type(media_type: &str) -> bool {
    media_type == "application/x-www-form-urlencoded"
}

pub(crate) fn is_multipart_media_type(media_type: &str) -> bool {
    media_type == "multipart/form-data"
}

pub(crate) fn is_supported_body_media_type(media_type: &str) -> bool {
    is_json_media_type(media_type) || is_form_media_type(media_type) || is_multipart_media_type(media_type)
}

pub(crate) fn declares_body(request: &Request) -> bool {
    request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > 0)
        || request.headers().contains_key(header::TRANSFER_ENCODING)
}

pub(crate) fn require_json_content_type(request: &Request) -> laravel::Result<()> {
    if media_type(request).is_some_and(|media_type| is_json_media_type(&media_type)) {
        return Ok(());
    }

    laravel::abort!(StatusCode::UNSUPPORTED_MEDIA_TYPE, "{JSON_CONTENT_TYPE_MESSAGE}");
}

pub(crate) fn parse_json<T: DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    require_json_content_type(request)?;
    let raw: Value = request.json()?;
    match serde_json::from_value(raw) {
        Ok(value) => Ok(value),
        Err(error) => laravel::abort!(422, "Invalid request payload: {error}"),
    }
}

pub(crate) fn is_inertia(request: &Request) -> bool {
    request.headers().contains_key("x-inertia")
}

pub(crate) fn wants_inertia_or_html(request: &Request) -> bool {
    is_inertia(request)
        || request
            .headers()
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|accept| accept.contains("text/html"))
}

/// Inertia shows any other response to a save in an error dialog, so the browser needs a redirect.
pub(crate) fn saved(is_inertia: bool, next_page: Redirect, api_response: impl IntoResponse) -> Response {
    if is_inertia {
        next_page.into_response()
    } else {
        api_response.into_response()
    }
}

/// Answers a request that met another save. The error itself stays a failure, so it still goes to the log.
pub(crate) fn ask_to_save_again(errors: &mut Errors) {
    errors.render(|error: &DatabaseError, request, _status| {
        if !met_another_save(error) {
            return None;
        }
        let status = StatusCode::CONFLICT;
        let message = SAVED_AT_THE_SAME_TIME;
        if !request.wants_json()
            && let Some(inertia) = request.inertia()
        {
            let error = json!({ "status": status.as_u16(), "message": message });
            let page = inertia.render("Error", props! { error => error });
            return Some((status, page).into_response());
        }
        Some((status, Json(json!({ "message": message }))).into_response())
    });
}

/// Returns a refused workspace save to its form with the reason under `errors.form`. The default
/// error page would replace the form and lose what the user typed.
pub(crate) fn return_refused_saves_to_form(errors: &mut Errors) {
    errors.respond(|response, error, request| {
        let refused = matches!(
            response.status(),
            StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY | StatusCode::TOO_MANY_REQUESTS
        );
        let workspace_save =
            is_inertia(request) && !request.method().is_safe() && request.uri().path().starts_with("/w/");
        if !refused || !workspace_save {
            return response;
        }

        Redirect::back()
            .with_errors(InvalidInput::new().with("form", refusal(error)))
            .into_response()
    });
}

/// The answer to a refused request. An error that already has a status keeps it, such as the freeze of a migration.
pub(crate) fn refused(error: laravel::Error) -> laravel::Error {
    if error.status() != StatusCode::INTERNAL_SERVER_ERROR && !error.is::<DatabaseError>() {
        return error;
    }
    match refusal_message(error) {
        Ok(message) => laravel::abort_with(StatusCode::UNPROCESSABLE_ENTITY, message),
        Err(failure) => failure,
    }
}

fn refusal(error: &laravel::Error) -> String {
    if error.downcast_ref().is_some_and(met_another_save) {
        return SAVED_AT_THE_SAME_TIME.to_string();
    }
    let Some(limit) = error.downcast_ref::<TooManyAttempts>() else {
        return error.to_string();
    };
    format!("Too many requests. {}", try_again_in(limit.retry_after().as_secs()))
}

pub(crate) fn try_again_in(seconds: u64) -> String {
    match seconds.div_ceil(60) {
        ..=1 => "Try again in a minute.".to_string(),
        minutes => format!("Try again in {minutes} minutes."),
    }
}
