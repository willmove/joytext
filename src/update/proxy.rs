//! Desktop launches often have no shell environment. Resolve the proxy on the
//! update worker for each attempt so that changing networks doesn't require a restart.
use std::env;
use ureq::Proxy;

pub(super) fn current() -> Option<Proxy> {
    let (server, exceptions) = match from_env(|key| env::var(key).ok()) {
        Some(server) => (server, Vec::new()),
        None => system()?,
    };
    let bypass = env::var("NO_PROXY")
        .or_else(|_| env::var("no_proxy"))
        .unwrap_or_default();
    with_exceptions(
        server,
        exceptions
            .iter()
            .map(String::as_str)
            .chain(bypass.split(',')),
    )
}

fn from_env(read: impl FnMut(&str) -> Option<String>) -> Option<Proxy> {
    // ureq checks ALL_PROXY first, even for an explicitly configured HTTPS proxy.
    [
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ]
    .into_iter()
    .filter_map(read)
    .find_map(|value| Proxy::new(value.trim()).ok())
}

// Attach bypass rules to the proxy itself. ureq then checks them again for each
// redirect, including the hop from github.com to the release asset CDN.
fn with_exceptions<'a>(proxy: Proxy, exceptions: impl Iterator<Item = &'a str>) -> Option<Proxy> {
    let mut builder = Proxy::builder(proxy.protocol())
        .host(proxy.host())
        .port(proxy.port());
    if let Some(username) = proxy.username() {
        builder = builder.username(username);
    }
    if let Some(password) = proxy.password() {
        builder = builder.password(password);
    }
    for pattern in exceptions.map(str::trim).filter(|v| !v.is_empty()) {
        builder = builder.no_proxy(pattern);
    }
    builder.build().ok()
}

#[cfg(target_os = "macos")]
fn system() -> Option<(Proxy, Vec<String>)> {
    use system_configuration::{
        core_foundation::{
            array::CFArray,
            base::{CFType, TCFType},
            number::CFNumber,
            string::CFString,
        },
        dynamic_store::SCDynamicStoreBuilder,
    };
    use ureq::ProxyProtocol;
    let settings = SCDynamicStoreBuilder::new("JoyText Update")
        .build()?
        .get_proxies()?;
    let number = |key: &str| {
        settings
            .find(CFString::new(key))?
            .downcast::<CFNumber>()?
            .to_i32()
    };
    let (protocol, host, port) = if number("HTTPSEnable") == Some(1) {
        // HTTPSProxy is an HTTP CONNECT proxy for HTTPS destinations.
        (ProxyProtocol::Http, "HTTPSProxy", "HTTPSPort")
    } else if number("SOCKSEnable") == Some(1) {
        (ProxyProtocol::Socks5h, "SOCKSProxy", "SOCKSPort")
    } else {
        return None;
    };
    let host = settings
        .find(CFString::new(host))?
        .downcast::<CFString>()?
        .to_string();
    let port = u16::try_from(number(port)?).ok()?;
    let server = Proxy::builder(protocol)
        .host(&host)
        .port(port)
        .build()
        .ok()?;
    let mut exceptions = Vec::new();
    if let Some(list) = settings
        .find(CFString::new("ExceptionsList"))
        .and_then(|v| v.downcast::<CFArray>())
    {
        for entry in list.iter() {
            // SystemConfiguration specifies ExceptionsList as an array of CFStrings.
            let value = unsafe { CFType::wrap_under_get_rule(*entry) };
            if let Some(pattern) = value.downcast::<CFString>() {
                exceptions.push(pattern.to_string());
            }
        }
    }
    Some((server, exceptions))
}

#[cfg(windows)]
fn system() -> Option<(Proxy, Vec<String>)> {
    let settings = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    if settings.get_u32("ProxyEnable").ok()? == 0 {
        return None;
    }
    let proxy = windows_server(&settings.get_string("ProxyServer").ok()?)?;
    let exceptions = settings
        .get_string("ProxyOverride")
        .unwrap_or_default()
        .split(';')
        .map(str::to_owned)
        .collect();
    Some((proxy, exceptions))
}

#[cfg(any(windows, test))]
fn windows_server(settings: &str) -> Option<Proxy> {
    let mut fallback = None;
    for item in settings.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        match item.split_once('=') {
            Some((scheme, server)) if scheme.trim().eq_ignore_ascii_case("https") => {
                return Proxy::new(server.trim()).ok();
            }
            Some((scheme, server)) if scheme.trim().eq_ignore_ascii_case("socks") => {
                fallback = Proxy::new(&format!("socks5h://{}", server.trim())).ok();
            }
            None => fallback = Proxy::new(item).ok(),
            _ => {}
        }
    }
    fallback
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system() -> Option<(Proxy, Vec<String>)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::ProxyProtocol;

    #[test]
    fn https_proxy_takes_precedence_over_all_proxy() {
        let proxy = from_env(|key| match key {
            "https_proxy" => Some("http://localhost:8080".into()),
            "ALL_PROXY" => Some("socks5://localhost:1080".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            (proxy.protocol(), proxy.port()),
            (ProxyProtocol::Http, 8080)
        );
        assert!(from_env(|_| None).is_none());
    }

    #[test]
    fn windows_selects_the_proxy_for_https_destinations() {
        let shared = windows_server("127.0.0.1:8080").unwrap();
        assert_eq!(shared.protocol(), ProxyProtocol::Http);
        assert_eq!(shared.port(), 8080);
        let split = windows_server("http=a:80; HTTPS=b:8081;socks=c:1080").unwrap();
        assert_eq!((split.host(), split.port()), ("b", 8081));
        assert_eq!(split.protocol(), ProxyProtocol::Http);
        assert!(windows_server("http=a:80").is_none());
        assert_eq!(
            windows_server("socks=c:1080").unwrap().protocol(),
            ProxyProtocol::Socks5h
        );
    }

    #[test]
    fn bypass_rules_follow_each_host_and_preserve_proxy_credentials() {
        let proxy = Proxy::new("http://user:p%40ss@localhost:8080").unwrap();
        let proxy = with_exceptions(
            proxy,
            ["api.github.com", " *.githubusercontent.com "].into_iter(),
        )
        .unwrap();
        assert_eq!(proxy.username(), Some("user"));
        assert_eq!(proxy.password(), Some("p@ss"));
        assert!(proxy.is_no_proxy(&"https://api.github.com/".parse().unwrap()));
        assert!(!proxy.is_no_proxy(&"https://github.com/".parse().unwrap()));
        assert!(
            proxy.is_no_proxy(
                &"https://release-assets.githubusercontent.com/"
                    .parse()
                    .unwrap()
            )
        );
    }
}
