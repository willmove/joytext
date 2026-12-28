use std::{sync::Arc, time::Duration};

/// Shared HTTPS defaults. Keep separate connection pools and redirect policies
/// for release downloads and untrusted Markdown content.
pub(crate) fn config(connect: u64, total: u64, redirects: u32) -> ureq::config::Config {
    // Match the existing Rust/MSVC build requirements without adding CMake.
    #[allow(
        deprecated,
        reason = "ring is the non-CMake rustls provider used by JoyText"
    )]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    ureq::Agent::config_builder()
        .https_only(true)
        .user_agent(concat!("JoyText/", env!("CARGO_PKG_VERSION")))
        .max_redirects(redirects)
        .timeout_connect(Some(Duration::from_secs(connect)))
        .timeout_global(Some(Duration::from_secs(total)))
        .tls_config(tls)
        .build()
}
