use laravel::foundation::ApplicationBuilder;
use laravel::http::client::{Client, reqwest};
use laravel::{Application, inertia, model};

use crate::http::middleware::{
    HandleInertiaRequests, example_middleware, remember_known_browser, set_request_language,
};
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_services(|app| {
            // A request's API key header and body go only to the address it was sent to.
            app.instance(
                Client::new().configure_transport(|transport| transport.redirect(reqwest::redirect::Policy::none())),
            );
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .routes(routes::web::without_session)
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.trust_proxies(["127.0.0.1", "::1"]);
            middleware.replace(laravel::http::middleware::TrimStrings::except([
                "csv_content",
                "csv_content_base64",
            ]));
            middleware.replace(laravel::http::middleware::ConvertEmptyStringsToNull::except([
                "csv_content",
                "csv_content_base64",
            ]));
            middleware.web(|web| {
                web.append(set_request_language)
                    .append(inertia::middleware(HandleInertiaRequests))
                    .append(example_middleware)
                    .append(remember_known_browser);
            });
        })
        .with_errors(|errors, _| {
            crate::http::json::ask_to_save_again(errors);
            crate::http::json::return_refused_saves_to_form(errors);
            crate::http::handlers::auth::remember_pages_of_refused_requests(errors);
        })
}

pub fn create() -> Application {
    configure().create()
}
