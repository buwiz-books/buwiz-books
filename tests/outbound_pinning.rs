use std::net::SocketAddr;
use std::time::{Duration, Instant};

use app::http::outbound::{ParsedOutboundUrl, pin_to_checked_addrs, send_for_status};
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
