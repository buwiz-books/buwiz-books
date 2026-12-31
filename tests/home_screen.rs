use laravel::testing::prelude::*;

/// Width and height, as the header of a PNG file says.
fn size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().expect("four bytes"));
    (number(16), number(20))
}

fn test_copy() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Books (test copy)")
        .create()
}

#[laravel::test(app = test_copy)]
async fn the_manifest_is_complete(app: Application) {
    let page = app.get("/login").await.text();
    assert!(page.contains(r#"<link rel="manifest" href="/manifest.webmanifest">"#));
    assert!(page.contains(r#"<meta name="apple-mobile-web-app-title" content="Books (test copy)">"#));
    assert!(page.contains(r#"<link rel="apple-touch-icon" href="/icons/apple-touch-icon.png">"#));

    let response = app.get("/manifest.webmanifest").await;
    response
        .assert_ok()
        .assert_header("content-type", "application/manifest+json");
    let manifest = response.json();
    assert_eq!(manifest["name"], "Books (test copy)");
    assert_eq!(manifest["short_name"], "Books (test copy)");
    assert_eq!(manifest["start_url"], "/home");
    assert_eq!(manifest["display"], "standalone");

    let icons = manifest["icons"].as_array().expect("icons");
    for wanted in ["192x192", "512x512"] {
        assert!(icons.iter().any(|icon| icon["sizes"] == wanted), "no icon of {wanted}");
    }
    for icon in icons {
        let file = app.get(icon["src"].as_str().expect("an address")).await;
        let (width, height) = size(file.assert_ok().bytes());
        assert_eq!(icon["sizes"], format!("{width}x{height}"));
    }
    let apple = app.get("/icons/apple-touch-icon.png").await;
    assert_eq!(size(apple.assert_ok().bytes()), (180, 180));
}

#[laravel::test]
async fn the_service_worker_is_served_from_the_root(app: Application) {
    // A service worker only sees the pages below its own address.
    let worker = app.get("/sw.js").await;
    worker.assert_ok().assert_header("content-type", "text/javascript");
    worker.assert_see("/offline.html");
    app.get("/offline.html").await.assert_ok().assert_see("No internet");
}
