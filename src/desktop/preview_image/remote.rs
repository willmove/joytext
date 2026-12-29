//! Fetch only explicit HTTPS image sources. Never forward document paths,
//! user credentials or cookies. Redirects require a separate trust decision.
use super::{MAX_FILE_BYTES, RenderedImage, cache, decode_at_width, read_bounded};
use std::{net::IpAddr, sync::LazyLock, time::Duration};
use ureq::{
    Agent, Error,
    config::Config,
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

pub(super) fn url(src: &str) -> Option<&str> {
    let src = src.trim().split('#').next()?;
    if src.len() > 8192 || !src.get(..8)?.eq_ignore_ascii_case("https://") {
        return None;
    }
    let uri = src.parse::<Uri>().ok()?;
    let authority = uri.authority()?.as_str();
    let host = uri.host()?;
    // Require a qualified DNS name, with no userinfo, numeric IP or custom port.
    let (_, suffix) = host.rsplit_once('.')?;
    if authority.strip_suffix(":443").unwrap_or(authority) != host
        || !suffix.bytes().any(|c| c.is_ascii_alphabetic())
        || ["localhost", "local", "internal", "lan"]
            .iter()
            .any(|s| suffix.eq_ignore_ascii_case(s))
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    Some(src)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..=19).contains(&b)))
        }
        IpAddr::V6(v6) => v6.segments()[0] & 0xe000 == 0x2000 && !v6.is_multicast(),
    }
}

#[derive(Debug)]
struct ImageResolver;

impl Resolver for ImageResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        // Validate the actual addresses used by the transport, avoiding a second
        // DNS lookup. Configured CONNECT proxies handle their own target DNS.
        let addresses = DefaultResolver::default().resolve(uri, config, timeout)?;
        let is_proxy = config.proxy().is_some_and(|proxy| proxy.uri() == uri);
        if !is_proxy && addresses.iter().any(|addr| !public_ip(addr.ip())) {
            return Err(Error::HostNotFound);
        }
        Ok(addresses)
    }
}

pub(super) fn load(src: &str, width: u32) -> Option<RenderedImage> {
    static CLIENT: LazyLock<Agent> = LazyLock::new(|| {
        Agent::with_parts(
            crate::http::config(Duration::from_secs(4), Duration::from_secs(10), 0),
            DefaultConnector::default(),
            ImageResolver,
        )
    });
    let src = url(src)?;
    let path = cache::path(src);
    if let Some(bytes) = path.as_deref().and_then(cache::read)
        && let Some(image) = decode_at_width(&bytes, width)
    {
        return Some(image);
    }
    let response = CLIENT.get(src).header("Accept", "image/*").call().ok()?;
    if response.status() != 200
        || response
            .body()
            .content_length()
            .is_some_and(|n| n > MAX_FILE_BYTES)
    {
        return None;
    }
    let lifetime = cache::lifetime(response.headers());
    let bytes = read_bounded(response.into_body().into_reader())?;
    // For non-cacheable sources keep the full image so resizing cannot cause a new request.
    let image = decode_at_width(&bytes, if lifetime.is_some() { width } else { 2048 })?;
    if let (Some(path), Some(lifetime)) = (path, lifetime) {
        let _ = cache::store(&path, lifetime, &bytes);
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_https_images_on_named_hosts() {
        assert_eq!(
            url("https://cdn.example.org:443/a?b=1#xy"),
            Some("https://cdn.example.org:443/a?b=1")
        );
        for src in [
            "http://site.test/a",
            "//host/a",
            "https://localhost/a",
            "https://127.0.0.1/a",
            "https://host.local/a",
            "https://[::1]/a",
            "https://name:pass@host.test/a",
            "https://example.org:8443/a",
            "https://example.org:123456/a",
            "file:///tmp/img.png",
        ] {
            assert!(url(src).is_none(), "{src}");
        }
        for address in [
            "127.0.0.1",
            "169.254.169.254",
            "192.168.1.2",
            "10.0.0.1",
            "172.16.1.2",
            "100.64.1.2",
            "::ffff:127.0.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(!public_ip(address.parse().unwrap()), "{address}");
        }
    }
}
