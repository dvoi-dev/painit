//! Shared HTTPS agent for outbound platform requests.
//!
//! Update checks and remote attachment downloads both talk to the network with
//! the operating system's root certificates and the pure-Rust TLS provider.

use std::sync::Arc;
use std::time::Duration;

/// Builds the agent used for all outbound HTTP(S) requests.
pub(crate) fn agent() -> Result<ureq::Agent, String> {
    let roots = root_certificates()?;
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::new_with_certs(&roots))
        .unversioned_rustls_crypto_provider(Arc::new(rustls_rustcrypto::provider()))
        .build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("painit/", env!("CARGO_PKG_VERSION")))
        .build();
    Ok(config.new_agent())
}

fn root_certificates() -> Result<Vec<ureq::tls::Certificate<'static>>, String> {
    let loaded = rustls_native_certs::load_native_certs();
    if loaded.certs.is_empty() {
        return Err("no operating-system root certificates were found".to_owned());
    }
    Ok(loaded
        .certs
        .iter()
        .map(|certificate| ureq::tls::Certificate::from_der(certificate.as_ref()).to_owned())
        .collect())
}
