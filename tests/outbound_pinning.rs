use std::net::SocketAddr;
use std::time::{Duration, Instant};

use app::http::outbound::{
    ParsedOutboundUrl, is_blocked_ip, pin_to_checked_addrs, send_for_status, validate_outbound_url,
};
use laravel::foundation::Application;
use laravel::http::client;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::timeout;

const UNRESOLVABLE_HOST: &str = "provider.books-pinning.invalid";

async fn serve_once(response: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let _ = socket.read(&mut request).await;
        socket.write_all(response.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });
    addr
}

fn checked(addr: SocketAddr) -> (String, ParsedOutboundUrl) {
    let url = format!("http://{UNRESOLVABLE_HOST}:{}/", addr.port());
    let parsed = ParsedOutboundUrl {
        normalized: url.clone(),
        host: UNRESOLVABLE_HOST.to_string(),
        port: addr.port(),
        addrs: vec![addr],
    };
    (url, parsed)
}

#[test]
fn only_public_addresses_are_allowed() {
    for (ip, blocked) in [
        ("10.0.0.5", true),
        ("100.64.0.1", true),
        ("169.254.169.254", true),
        ("192.0.0.1", true),
        ("192.0.0.255", true),
        ("192.0.1.1", false),
        ("198.17.255.255", false),
        ("198.18.0.0", true),
        ("198.19.255.255", true),
        ("198.20.0.0", false),
        ("239.255.255.255", true),
        ("240.0.0.1", true),
        ("255.255.255.255", true),
        ("93.184.216.34", false),
        ("::1", true),
        ("::10.0.0.5", true),
        ("::ffff:10.0.0.5", true),
        ("::ffff:93.184.216.34", false),
        ("::ffff:0:10.0.0.5", true),
        ("64:ff9b::10.0.0.5", true),
        ("64:ff9b::93.184.216.34", true),
        ("64:ff9b:1::1", true),
        ("64:ff9b:2::1", false),
        ("2001::1", true),
        ("2001:0:ffff::1", true),
        ("2001:1::1", false),
        ("2002::1", true),
        ("2002:ffff::1", true),
        ("2003::1", false),
        ("fd00::1", true),
        ("fe80::1", true),
        ("2606:4700:4700::1111", false),
    ] {
        assert_eq!(is_blocked_ip(ip.parse().unwrap()), blocked, "{ip}");
    }
}

#[test]
fn the_checked_host_is_the_host_the_client_connects_to() {
    for (url, target) in [
        ("https://hooks.example.test/books", Some(("hooks.example.test", 443))),
        (
            "https://hooks.example.test:8443/books",
            Some(("hooks.example.test", 8443)),
        ),
        ("https://HOOKS.example.test?a=b@c", Some(("hooks.example.test", 443))),
        ("https://93.184.216.34:80/", Some(("93.184.216.34", 80))),
        (
            "https://[2606:4700:4700::1111]:444/",
            Some(("2606:4700:4700::1111", 444)),
        ),
        (r"https://10.0.0.5\x.example.test/", None),
        (r"https://10.0.0.5\@example.test/", None),
        (r"https:\\10.0.0.5/", None),
        ("https://example.test@10.0.0.5/", None),
        ("https://name:secret@example.test/", None),
        ("https://10.0.0.5:8443/", None),
        ("https://10.0.0.5:/", None),
        ("https://example.test:99999/", None),
        ("https://example.test:port/", None),
        ("https://167772165/", None),
        ("https://0x0a000005/", None),
        ("https://012.0.0.5/", None),
        ("https://10.5/", None),
        ("https://%31%30.0.0.5/", None),
        ("https://10.0.0.5./", None),
        ("https://localhost./", None),
        ("https://LOCALHOST/", None),
        ("https://db.internal./", None),
        ("https://[::1]/", None),
        ("https://[::ffff:10.0.0.5]/", None),
        ("https://[64:ff9b::a00:5]/", None),
        ("http://example.test/", None),
        ("ftp://example.test/", None),
        ("example.test", None),
        ("https:///", None),
    ] {
        let checked = validate_outbound_url(url, false).ok();
        assert_eq!(
            checked.as_ref().map(|checked| (checked.host.as_str(), checked.port)),
            target,
            "{url}"
        );
    }
}

#[laravel::test]
async fn pinned_requests_connect_to_the_checked_address(_app: Application) -> laravel::Result<()> {
    let addr = serve_once("HTTP/1.1 200 OK\r\ncontent-length: 6\r\nconnection: close\r\n\r\npinned").await;
    let (url, target) = checked(addr);

    let response = pin_to_checked_addrs(client::get(url), &target).await?;

    assert_eq!(response.text(), "pinned");
    Ok(())
}

#[laravel::test]
async fn pinned_requests_do_not_follow_redirects(_app: Application) -> laravel::Result<()> {
    let addr = serve_once(
        "HTTP/1.1 302 Found\r\nlocation: http://169.254.169.254/latest/meta-data\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
    )
    .await;
    let (url, target) = checked(addr);

    let response = pin_to_checked_addrs(client::get(url), &target).await?;

    assert_eq!(response.status(), 302);
    Ok(())
}

#[laravel::test]
async fn the_status_is_enough_and_an_endless_body_is_cut_off(_app: Application) -> laravel::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (url, target) = checked(listener.local_addr()?);
    let receiver = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let _ = socket.read(&mut request).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
        while socket.write_all(&[b'x'; 65536]).await.is_ok() {}
    });

    let status = timeout(Duration::from_secs(2), send_for_status(client::post(url), &target))
        .await
        .expect("the status arrives before the body ends")?;

    assert_eq!(status, 200);
    timeout(Duration::from_secs(5), receiver)
        .await
        .expect("the connection is closed")
        .unwrap();
    Ok(())
}

#[laravel::test]
async fn a_receiver_that_never_answers_is_given_ten_seconds(_app: Application) -> laravel::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (url, target) = checked(listener.local_addr()?);
    let started = Instant::now();

    let error = send_for_status(client::post(url), &target).await.unwrap_err();

    assert!(matches!(&error, client::Error::Connection(connection) if connection.is_timeout()));
    assert!(
        (9..20).contains(&started.elapsed().as_secs()),
        "{:?}",
        started.elapsed()
    );
    Ok(())
}
