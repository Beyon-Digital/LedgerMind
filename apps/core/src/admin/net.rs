//! Outbound HTTP to admin-supplied URLs, hardened against SSRF.
//!
//! The admin console lets a platform operator point core at an arbitrary
//! provider URL, so every outbound call made on that URL (model discovery)
//! goes through this module:
//!
//! - `https` is required, except for the exact hosts `localhost`, `127.0.0.1`,
//!   `::1` and `host.docker.internal` (local model servers);
//! - the host is resolved HERE and every resolved address is classified.
//!   Link-local (169.254.0.0/16 including cloud metadata, fe80::/10),
//!   unspecified, multicast and reserved ranges are always refused. Loopback
//!   and private (RFC 1918, CGNAT, ULA) ranges are refused unless the host is
//!   one of the local names above;
//! - the connection is pinned to the validated addresses
//!   (`resolve_to_addrs`), so a second DNS answer cannot redirect it
//!   (DNS rebinding);
//! - redirects are never followed, proxies from the environment are ignored,
//!   the whole call has a 10 s budget and the response body is capped at
//!   2 MiB while streaming.
//!
//! Errors carry sanitised static reasons only: never the URL query, a header
//! value or the upstream body.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use reqwest::{redirect::Policy, Url};

/// Total budget for one outbound call (DNS, connect, request, body).
pub const TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
/// Hard cap on the response body, enforced while streaming.
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Coarse classification of a destination address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddrClass {
    Public,
    Loopback,
    /// RFC 1918, CGNAT (100.64/10), ULA (fc00::/7), site-local.
    Private,
    LinkLocal,
    Unspecified,
    Multicast,
    /// Documentation, benchmarking, broadcast, reserved and NAT64 blocks.
    Reserved,
}

impl AddrClass {
    fn describe(self) -> &'static str {
        match self {
            AddrClass::Public => "public",
            AddrClass::Loopback => "loopback",
            AddrClass::Private => "private",
            AddrClass::LinkLocal => "link-local",
            AddrClass::Unspecified => "unspecified",
            AddrClass::Multicast => "multicast",
            AddrClass::Reserved => "reserved",
        }
    }
}

fn classify_v4(ip: Ipv4Addr) -> AddrClass {
    let [a, b, c, _] = ip.octets();
    if ip.is_unspecified() || a == 0 {
        AddrClass::Unspecified
    } else if ip.is_loopback() {
        AddrClass::Loopback
    } else if ip.is_link_local() {
        AddrClass::LinkLocal
    } else if ip.is_multicast() {
        AddrClass::Multicast
    } else if ip.is_private() || (a == 100 && (b & 0xC0) == 64) {
        AddrClass::Private
    } else if ip.is_broadcast()
        || a >= 240
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 198 && (b & 0xFE) == 18)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
    {
        AddrClass::Reserved
    } else {
        AddrClass::Public
    }
}

fn classify_v6(ip: Ipv6Addr) -> AddrClass {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return classify_v4(v4);
    }
    let seg = ip.segments();
    if ip.is_unspecified() {
        AddrClass::Unspecified
    } else if ip.is_loopback() {
        AddrClass::Loopback
    } else if ip.is_multicast() {
        AddrClass::Multicast
    } else if (seg[0] & 0xFFC0) == 0xFE80 {
        AddrClass::LinkLocal
    } else if (seg[0] & 0xFE00) == 0xFC00 || (seg[0] & 0xFFC0) == 0xFEC0 {
        // ULA (includes the AWS IPv6 metadata address fd00:ec2::254) and the
        // deprecated site-local block.
        AddrClass::Private
    } else if seg[0] == 0x0064 && seg[1] == 0xFF9B {
        // NAT64: would let an IPv6 literal reach any IPv4 address.
        AddrClass::Reserved
    } else if seg[0] == 0x2001 && seg[1] == 0x0DB8 {
        AddrClass::Reserved
    } else {
        AddrClass::Public
    }
}

/// Classify one destination address (IPv4-mapped IPv6 is unwrapped).
pub fn classify_ip(ip: IpAddr) -> AddrClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => classify_v6(v6),
    }
}

/// True for the exact local-server host names that may use plain http and
/// loopback/private addresses.
pub fn is_local_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1" | "[::1]" | "host.docker.internal"
    )
}

/// Whether `class` may be connected to. `allow_local` is true only for the
/// exact local host names.
pub fn address_allowed(class: AddrClass, allow_local: bool) -> bool {
    match class {
        AddrClass::Public => true,
        AddrClass::Loopback | AddrClass::Private => allow_local,
        AddrClass::LinkLocal
        | AddrClass::Unspecified
        | AddrClass::Multicast
        | AddrClass::Reserved => false,
    }
}

/// Why a target was rejected before any connection was attempted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// The URL itself is unusable (shape, scheme, credentials).
    InvalidUrl(&'static str),
    /// The destination address is not allowed (SSRF policy).
    Refused(String),
    /// DNS did not answer or returned nothing.
    Resolve,
    /// The 10 s budget was exhausted.
    Timeout,
    /// The connection or TLS handshake failed.
    Connect,
    /// The upstream answered with a redirect (never followed).
    Redirect,
    /// The body exceeded [`MAX_BODY_BYTES`].
    TooLarge,
    /// Any other transport failure.
    Transport,
}

/// A URL whose host has been resolved and policy-checked.
#[derive(Debug, Clone)]
pub struct Target {
    pub url: Url,
    /// Hostname (or IP literal) for audit lines; never includes credentials.
    pub host: String,
    /// Validated addresses to pin for a DNS name (empty for IP literals).
    pub pinned: Vec<SocketAddr>,
}

/// Pure policy check over an already-resolved address set.
pub fn validate_resolved(url: &Url, resolved: &[IpAddr]) -> Result<Target, NetError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(NetError::InvalidUrl("the URL must not embed credentials"));
    }
    let host = url
        .host_str()
        .ok_or(NetError::InvalidUrl("the URL must include a host"))?
        .to_string();
    let allow_local = is_local_host(&host);
    match url.scheme() {
        "https" => {}
        "http" if allow_local => {}
        _ => {
            return Err(NetError::InvalidUrl(
                "https is required (http is allowed only for localhost and host.docker.internal)",
            ))
        }
    }
    if resolved.is_empty() {
        return Err(NetError::Resolve);
    }
    for ip in resolved {
        let class = classify_ip(*ip);
        if !address_allowed(class, allow_local) {
            return Err(NetError::Refused(format!(
                "the host resolves to a {} address, which is not allowed",
                class.describe()
            )));
        }
    }
    let pinned = if ip_literal(&host).is_some() {
        Vec::new()
    } else {
        resolved.iter().map(|ip| SocketAddr::new(*ip, 0)).collect()
    };
    Ok(Target {
        url: url.clone(),
        host,
        pinned,
    })
}

/// The IP address when `host` (as `Url::host_str` renders it, IPv6 in
/// brackets) is a literal rather than a DNS name.
fn ip_literal(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .ok()
}

/// Resolve `url`'s host (IP literals resolve to themselves) and validate it.
pub async fn resolve_target(url: &Url) -> Result<Target, NetError> {
    let host = url
        .host_str()
        .ok_or(NetError::InvalidUrl("the URL must include a host"))?
        .to_string();
    let resolved: Vec<IpAddr> = match ip_literal(&host) {
        Some(literal) => vec![literal],
        None => {
            let port = url.port_or_known_default().unwrap_or(443);
            let name = host.clone();
            // `to_socket_addrs` blocks; keep it off the async workers.
            let lookup = tokio::task::spawn_blocking(move || {
                use std::net::ToSocketAddrs;
                (name.as_str(), port)
                    .to_socket_addrs()
                    .map(|addrs| addrs.map(|a| a.ip()).collect::<Vec<_>>())
            });
            match tokio::time::timeout(TOTAL_TIMEOUT, lookup).await {
                Err(_) => return Err(NetError::Timeout),
                Ok(Ok(Ok(addrs))) => addrs,
                Ok(_) => return Err(NetError::Resolve),
            }
        }
    };
    validate_resolved(url, &resolved)
}

/// A successful (any status) upstream answer.
#[derive(Debug)]
pub struct Fetched {
    pub status: u16,
    pub body: Vec<u8>,
    /// The `Content-Type` header, if the upstream sent one.
    pub content_type: Option<String>,
    /// The `Location` header of a redirect, if the upstream sent one.
    pub location: Option<String>,
}

/// A client that can reach only the validated addresses: no redirects, no
/// proxy, and the whole-call budget.
fn client(target: &Target) -> Result<reqwest::Client, NetError> {
    let mut builder = reqwest::Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .timeout(TOTAL_TIMEOUT)
        .user_agent("ledgermind-core");
    if !target.pinned.is_empty() {
        builder = builder.resolve_to_addrs(&target.host, &target.pinned);
    }
    builder.build().map_err(|_| NetError::Transport)
}

/// `POST` a JSON body to the validated target, under the rules of [`get`]. Only
/// the status comes back: the answer's body is not read.
pub async fn post(
    target: &Target,
    headers: &[(&'static str, String)],
    body: String,
) -> Result<u16, NetError> {
    let mut request = client(target)?
        .post(target.url.clone())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    for (name, value) in headers {
        request = request.header(*name, value.as_str());
    }
    let response = request.send().await.map_err(map_reqwest_error)?;
    Ok(response.status().as_u16())
}

/// `GET` the validated target with the given headers. The connection is
/// pinned to the validated addresses, redirects are refused, and the body is
/// capped while streaming. Header values (credentials) are never logged.
pub async fn get(target: &Target, headers: &[(&'static str, String)]) -> Result<Fetched, NetError> {
    let page = get_page(target, headers).await?;
    if (300..400).contains(&page.status) {
        return Err(NetError::Redirect);
    }
    Ok(page)
}

/// Like [`get`], but a redirect is an answer, not an error: its status and
/// `Location` come back so a caller that follows redirects can validate every
/// hop (resolve, classify, pin) before it connects, exactly as for the first.
pub async fn get_page(
    target: &Target,
    headers: &[(&'static str, String)],
) -> Result<Fetched, NetError> {
    let client = client(target)?;
    let mut request = client.get(target.url.clone());
    for (name, value) in headers {
        request = request.header(*name, value.as_str());
    }
    let work = async {
        let mut response = request.send().await.map_err(map_reqwest_error)?;
        let status = response.status();
        let header = |name: reqwest::header::HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        };
        let content_type = header(reqwest::header::CONTENT_TYPE);
        let location = header(reqwest::header::LOCATION);
        if response
            .content_length()
            .is_some_and(|len| len > MAX_BODY_BYTES as u64)
        {
            return Err(NetError::TooLarge);
        }
        let mut body: Vec<u8> = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(map_reqwest_error)? {
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(NetError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Fetched {
            status: status.as_u16(),
            body,
            content_type,
            location,
        })
    };
    match tokio::time::timeout(TOTAL_TIMEOUT, work).await {
        Ok(result) => result,
        Err(_) => Err(NetError::Timeout),
    }
}

fn map_reqwest_error(error: reqwest::Error) -> NetError {
    if error.is_timeout() {
        NetError::Timeout
    } else if error.is_connect() {
        NetError::Connect
    } else {
        NetError::Transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(raw: &str) -> IpAddr {
        raw.parse().unwrap()
    }

    #[test]
    fn address_classification_table() {
        use AddrClass::*;
        let table = [
            ("8.8.8.8", Public),
            ("93.184.216.34", Public),
            ("2606:4700:4700::1111", Public),
            ("127.0.0.1", Loopback),
            ("127.255.255.254", Loopback),
            ("::1", Loopback),
            ("10.0.0.5", Private),
            ("172.16.0.1", Private),
            ("172.31.255.255", Private),
            ("172.32.0.1", Public),
            ("192.168.65.254", Private),
            ("100.64.0.1", Private),
            ("100.100.100.200", Private),
            ("100.128.0.1", Public),
            ("fd00:ec2::254", Private),
            ("fc00::1", Private),
            ("169.254.169.254", LinkLocal),
            ("169.254.0.1", LinkLocal),
            ("fe80::1", LinkLocal),
            ("0.0.0.0", Unspecified),
            ("0.1.2.3", Unspecified),
            ("::", Unspecified),
            ("224.0.0.1", Multicast),
            ("239.255.255.255", Multicast),
            ("ff02::1", Multicast),
            ("255.255.255.255", Reserved),
            ("240.0.0.1", Reserved),
            ("192.0.2.1", Reserved),
            ("198.51.100.7", Reserved),
            ("203.0.113.9", Reserved),
            ("198.18.0.1", Reserved),
            ("2001:db8::1", Reserved),
            ("64:ff9b::a9fe:a9fe", Reserved),
            // IPv4-mapped IPv6 is judged by the embedded IPv4 address.
            ("::ffff:169.254.169.254", LinkLocal),
            ("::ffff:127.0.0.1", Loopback),
            ("::ffff:10.1.1.1", Private),
            ("::ffff:8.8.8.8", Public),
        ];
        for (raw, expected) in table {
            assert_eq!(classify_ip(ip(raw)), expected, "{raw}");
        }
    }

    #[test]
    fn address_policy_matrix() {
        use AddrClass::*;
        assert!(address_allowed(Public, false));
        assert!(address_allowed(Public, true));
        for class in [Loopback, Private] {
            assert!(!address_allowed(class, false), "{class:?}");
            assert!(address_allowed(class, true), "{class:?}");
        }
        for class in [LinkLocal, Unspecified, Multicast, Reserved] {
            assert!(!address_allowed(class, false), "{class:?}");
            assert!(!address_allowed(class, true), "{class:?}");
        }
    }

    #[test]
    fn local_hosts_are_an_exact_list() {
        for host in [
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "::1",
            "[::1]",
            "host.docker.internal",
        ] {
            assert!(is_local_host(host), "{host}");
        }
        for host in [
            "127.0.0.2",
            "localhost.evil.example",
            "evil-localhost",
            "10.0.0.1",
            "host.docker.internal.evil.example",
            "api.openai.com",
        ] {
            assert!(!is_local_host(host), "{host}");
        }
    }

    fn validate(raw: &str, resolved: &[&str]) -> Result<Target, NetError> {
        let url = Url::parse(raw).unwrap();
        let ips: Vec<IpAddr> = resolved.iter().map(|r| ip(r)).collect();
        validate_resolved(&url, &ips)
    }

    #[test]
    fn https_public_host_is_pinned_to_its_resolved_addresses() {
        let target = validate("https://api.openai.com/v1/models", &["104.18.7.192"]).unwrap();
        assert_eq!(target.host, "api.openai.com");
        assert_eq!(target.pinned.len(), 1);
        assert_eq!(target.pinned[0].ip(), ip("104.18.7.192"));
    }

    #[test]
    fn ip_literals_are_not_pinned() {
        let target = validate("http://127.0.0.1:8790/v1/models", &["127.0.0.1"]).unwrap();
        assert!(target.pinned.is_empty());
        let target = validate("https://8.8.8.8/v1/models", &["8.8.8.8"]).unwrap();
        assert!(target.pinned.is_empty());
    }

    #[test]
    fn metadata_and_link_local_are_refused_even_for_local_names() {
        assert!(matches!(
            validate(
                "https://169.254.169.254/latest/meta-data",
                &["169.254.169.254"]
            ),
            Err(NetError::Refused(_))
        ));
        // A name that resolves to the metadata address is refused...
        assert!(matches!(
            validate("https://metadata.evil.example/", &["169.254.169.254"]),
            Err(NetError::Refused(_))
        ));
        // ...even when it is one of the local names.
        assert!(matches!(
            validate("http://host.docker.internal:8790/", &["169.254.169.254"]),
            Err(NetError::Refused(_))
        ));
        // One bad answer among good ones refuses the whole set (rebinding).
        assert!(matches!(
            validate(
                "https://mixed.evil.example/",
                &["8.8.8.8", "169.254.169.254"]
            ),
            Err(NetError::Refused(_))
        ));
    }

    #[test]
    fn private_and_loopback_need_a_local_host_name() {
        assert!(matches!(
            validate("https://internal.example/", &["10.0.0.7"]),
            Err(NetError::Refused(_))
        ));
        assert!(matches!(
            validate("https://rebind.example/", &["127.0.0.1"]),
            Err(NetError::Refused(_))
        ));
        assert!(matches!(
            validate("http://127.0.0.2:8000/", &["127.0.0.2"]),
            Err(NetError::InvalidUrl(_))
        ));
        assert!(validate("http://localhost:11434/v1", &["127.0.0.1", "::1"]).is_ok());
        assert!(validate("http://host.docker.internal:1234/v1", &["192.168.65.254"]).is_ok());
        assert!(validate("https://host.docker.internal/v1", &["172.17.0.1"]).is_ok());
    }

    #[test]
    fn plain_http_only_for_local_names() {
        assert!(matches!(
            validate("http://api.openai.com/v1", &["104.18.7.192"]),
            Err(NetError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate("ftp://api.openai.com/v1", &["104.18.7.192"]),
            Err(NetError::InvalidUrl(_))
        ));
    }

    #[test]
    fn credentials_and_empty_resolution_are_rejected() {
        assert!(matches!(
            validate("https://user:pw@api.openai.com/v1", &["104.18.7.192"]),
            Err(NetError::InvalidUrl(_))
        ));
        assert_eq!(
            validate("https://nowhere.example/", &[]).unwrap_err(),
            NetError::Resolve
        );
    }

    #[test]
    fn refusal_text_never_includes_the_url() {
        let error = validate("https://u.example/secret?key=sk-1", &["10.0.0.1"]).unwrap_err();
        let NetError::Refused(message) = error else {
            panic!("expected a refusal");
        };
        assert!(!message.contains("sk-1") && !message.contains("u.example"));
    }
}
