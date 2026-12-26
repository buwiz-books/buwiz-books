use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use laravel::http::StatusCode;
use laravel::http::client::{self, PendingRequest, reqwest};
use laravel::time::ToSpan;

pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || a == 0
        // Carrier-grade NAT 100.64.0.0/10
        || (a == 100 && (64..=127).contains(&b))
        // Cloud metadata / link-local 169.254.0.0/16
        || (a == 169 && b == 254)
        // IETF protocol assignments 192.0.0.0/24
        || (a == 192 && b == 0 && c == 0)
        // Network tests 198.18.0.0/15
        || (a == 198 && (18..=19).contains(&b))
        // Reserved 240.0.0.0/4
        || a >= 240
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    // An IPv4 address inside an IPv6 one: compatible ::/96, mapped ::ffff:0:0/96 and translated ::ffff:0:0:0/96.
    if let [0, 0, 0, 0, 0, 0 | 0xffff, ..] | [0, 0, 0, 0, 0xffff, 0, ..] = segments {
        let [.., a, b, c, d] = ip.octets();
        return is_blocked_ipv4(Ipv4Addr::new(a, b, c, d));
    }
    let seg0 = segments[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local fc00::/7
        || (seg0 & 0xfe00) == 0xfc00
        // Link-local fe80::/10
        || (seg0 & 0xffc0) == 0xfe80
        // NAT64 64:ff9b::/96 and 64:ff9b:1::/48
        || matches!(segments, [0x64, 0xff9b, 0, 0, 0, 0, ..] | [0x64, 0xff9b, 1, ..])
        // Teredo 2001::/32
        || (seg0 == 0x2001 && segments[1] == 0)
        // 6to4 2002::/16
        || seg0 == 0x2002
}

#[derive(Debug, Clone)]
pub struct ParsedOutboundUrl {
    pub normalized: String,
    pub host: String,
    pub port: u16,
    /// Addresses `verify_outbound_target` resolved and checked; empty when it did not resolve.
    pub addrs: Vec<SocketAddr>,
}

/// Validates a URL for scheme and SSRF safety (blocks loopback, private, link-local,
/// cloud metadata, and local hostnames).
pub fn validate_outbound_url(raw_url: &str, allow_local_dev: bool) -> laravel::Result<ParsedOutboundUrl> {
    let url = raw_url.trim();
    if !url.contains("://") {
        return Err(laravel::Error::msg("URL must include scheme (https://)"));
    }
    // The HTTP client parses the URL the same way, so the host checked here is the host it connects to.
    let parsed = reqwest::Url::parse(url).map_err(|err| laravel::Error::msg(format!("Invalid URL: {err}")))?;
    match parsed.scheme() {
        "https" => {}
        "http" if allow_local_dev => {}
        "http" => return Err(laravel::Error::msg("URL must use https://")),
        other => return Err(laravel::Error::msg(format!("Unsupported URL scheme '{other}'"))),
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(laravel::Error::msg("URL must not contain a user name or password"));
    }
    let (Some(host), Some(port)) = (parsed.host_str(), parsed.port_or_known_default()) else {
        return Err(laravel::Error::msg("URL host cannot be empty"));
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');

    if !allow_local_dev {
        let name = host.trim_end_matches('.');
        if name == "localhost"
            || name.ends_with(".localhost")
            || name.ends_with(".local")
            || name.ends_with(".internal")
        {
            return Err(laravel::Error::msg(format!("Host '{host}' is blocked by SSRF policy")));
        }
        if let Ok(ip) = host.parse::<IpAddr>()
            && is_blocked_ip(ip)
        {
            return Err(laravel::Error::msg(format!("IP '{ip}' is blocked by SSRF policy")));
        }
    }

    Ok(ParsedOutboundUrl {
        normalized: url.to_string(),
        host: host.to_string(),
        port,
        addrs: Vec::new(),
    })
}

/// Resolves DNS at call time and rejects any resolved private/loopback/metadata IP.
pub async fn verify_outbound_target(raw_url: &str, allow_local_dev: bool) -> laravel::Result<ParsedOutboundUrl> {
    let parsed = validate_outbound_url(raw_url, allow_local_dev)?;
    if allow_local_dev {
        return Ok(parsed);
    }

    // In unit/feature test environments with faked HTTP clients, skip live DNS resolution
    // so deterministic test URLs like https://hooks.example.test never depend on external DNS.
    if std::env::var("APP_ENV").as_deref() == Ok("testing") || cfg!(test) {
        return Ok(parsed);
    }

    let addrs = tokio::net::lookup_host((parsed.host.as_str(), parsed.port))
        .await
        .map_err(|e| laravel::Error::msg(format!("Failed to resolve host '{}': {e}", parsed.host)))?;

    let addrs: Vec<SocketAddr> = addrs.collect();
    for addr in &addrs {
        if is_blocked_ip(addr.ip()) {
            return Err(laravel::Error::msg(format!(
                "Host '{}' resolved to blocked IP '{}'",
                parsed.host,
                addr.ip()
            )));
        }
    }

    if addrs.is_empty() {
        return Err(laravel::Error::msg(format!(
            "Host '{}' did not resolve to any IP address",
            parsed.host
        )));
    }

    Ok(ParsedOutboundUrl { addrs, ..parsed })
}

/// Connects to the addresses `verify_outbound_target` checked instead of resolving the host again,
/// bypassing any proxy, which would resolve the host itself, and refuses redirects, which could
/// otherwise lead to a host that was never checked.
pub fn pin_to_checked_addrs(request: PendingRequest, target: &ParsedOutboundUrl) -> PendingRequest {
    let host = target.host.clone();
    let addrs = target.addrs.clone();
    request.configure_transport(move |transport| {
        let transport = transport.no_proxy().redirect(reqwest::redirect::Policy::none());
        if addrs.is_empty() {
            transport
        } else {
            transport.resolve_to_addrs(&host, &addrs)
        }
    })
}

/// Sends a request to the checked addresses and closes the connection once the status is there. The body has no size
/// limit, so it is not read.
pub async fn send_for_status(request: PendingRequest, target: &ParsedOutboundUrl) -> Result<StatusCode, client::Error> {
    let response = pin_to_checked_addrs(request, target)
        .timeout(10.seconds())
        .stream()
        .await?;
    Ok(response.status())
}
