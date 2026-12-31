use laravel::http::{IntoResponse, Json, Response, header};
use serde_json::{Value, json};

/// Tells a phone how the app looks on the Home Screen. The name setting keeps a test copy and the live copy apart.
pub async fn show() -> Response {
    let name = &laravel::config().app.name;
    let icons: Vec<Value> = [192, 512]
        .into_iter()
        .flat_map(|size| ["any", "maskable"].map(|purpose| (size, purpose)))
        .map(|(size, purpose)| {
            json!({
                "src": format!("/icons/icon-{size}.png"),
                "sizes": format!("{size}x{size}"),
                "type": "image/png",
                "purpose": purpose,
            })
        })
        .collect();

    (
        [(header::CONTENT_TYPE, "application/manifest+json")],
        Json(json!({
            "name": name,
            "short_name": name,
            "id": "/home",
            "start_url": "/home",
            "scope": "/",
            "display": "standalone",
            "background_color": "#f8fafc",
            "theme_color": "#0f172a",
            "icons": icons,
        })),
    )
        .into_response()
}
