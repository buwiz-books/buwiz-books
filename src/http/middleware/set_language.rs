use laravel::http::{HeaderValue, Next, Request, Response, header, middleware};
use laravel::lang;

use crate::models::User;

/// The language the person picked, else the one of the browser, else English.
#[middleware]
pub async fn set_request_language(mut request: Request, next: Next) -> laravel::Result<Response> {
    let person: Option<User> = request.user().await?;
    let picked = person.and_then(|person| person.locale);
    if picked.is_none() {
        call_tagalog_fil(&mut request);
    }
    lang::set_locale(picked.unwrap_or_else(|| request.preferred_locale()));

    Ok(next.run(request).await)
}

/// Some browsers ask for Tagalog as `tl`, and its texts are in `fil.json`.
fn call_tagalog_fil(request: &mut Request) {
    let Some(asked) = request.header("accept-language") else {
        return;
    };
    let languages: Vec<String> = asked
        .split(',')
        .map(|language| {
            let language = language.trim();
            let end = language.find(['-', ';']).unwrap_or(language.len());
            if language[..end].trim().eq_ignore_ascii_case("tl") {
                format!("fil{}", &language[end..])
            } else {
                language.to_owned()
            }
        })
        .collect();
    if let Ok(languages) = HeaderValue::from_str(&languages.join(",")) {
        request.headers_mut().insert(header::ACCEPT_LANGUAGE, languages);
    }
}
