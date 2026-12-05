//! Shared TLS configuration for PostgreSQL, MySQL, and Redis connections.
//!
//! All database adapters share `rustls` backed by `aws-lc-rs`, whose default
//! key-exchange preference puts hybrid post-quantum `X25519MLKEM768` first and
//! falls back cleanly to classical `X25519` / `secp256r1` when a server does
//! not yet advertise ML-KEM.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{
    CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme,
};

use crate::error::{AppError, AppResult};
use crate::models::TlsMode;

/// Installs the `aws-lc-rs` rustls crypto provider (which prefers hybrid
/// `X25519MLKEM768` key exchange) as the process default so drivers that build
/// their own `rustls::ClientConfig` (such as `mysql_async`) use it too.
pub(crate) fn ensure_crypto_provider() -> Arc<CryptoProvider> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    provider
}

/// Builds a `rustls::ClientConfig` matching `tls_mode` and an optional custom
/// CA PEM bundle (`ca_cert_path`).
///
/// - `TlsMode::Preferred` without a custom CA encrypts the transport without
///   verifying the server certificate or hostname, matching libpq's
///   `sslmode=prefer` and existing MySQL/Redis behavior.
/// - `TlsMode::Required`, or any profile with `ca_cert_path`, strictly verifies
///   the server certificate chain and hostname against system roots plus any
///   custom CA certificates.
pub(crate) fn build_client_config(
    tls_mode: &TlsMode,
    ca_cert_path: Option<&str>,
) -> AppResult<ClientConfig> {
    let provider = ensure_crypto_provider();
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|error| AppError::Database(format!("could not configure TLS: {error}")))?;

    if ca_cert_path.is_none() && matches!(tls_mode, TlsMode::Preferred) {
        return Ok(builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoCertificateVerification::new(&provider)))
            .with_no_client_auth());
    }

    let roots = load_root_store(ca_cert_path)?;
    Ok(builder.with_root_certificates(roots).with_no_client_auth())
}

fn load_root_store(ca_cert_path: Option<&str>) -> AppResult<RootCertStore> {
    let mut roots = RootCertStore::empty();

    #[cfg(target_os = "android")]
    if ca_cert_path.is_none() {
        return Err(AppError::InvalidInput(
            "Android TLS requires the platform CA bundle".into(),
        ));
    }

    #[cfg(not(target_os = "android"))]
    {
        let native = rustls_native_certs::load_native_certs();
        for cert in native.certs {
            let _ = roots.add(cert);
        }
    }

    if let Some(path) = ca_cert_path {
        let pem = std::fs::read(path).map_err(|error| {
            AppError::InvalidInput(format!("could not read CA certificate {path}: {error}"))
        })?;
        let certificates = pem::parse_many(&pem).map_err(|error| {
            AppError::InvalidInput(format!("could not parse CA certificate {path}: {error}"))
        })?;
        if certificates.is_empty() {
            return Err(AppError::InvalidInput(
                "CA bundle contains no certificates".into(),
            ));
        }
        for certificate in certificates {
            if certificate.tag() != "CERTIFICATE" {
                return Err(AppError::InvalidInput(
                    "CA bundle must contain certificates only".into(),
                ));
            }
            let der = CertificateDer::from(certificate.into_contents());
            roots.add(der).map_err(|error| {
                AppError::InvalidInput(format!("could not parse CA certificate: {error}"))
            })?;
        }
    } else if roots.is_empty() {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }

    Ok(roots)
}

/// Parses a profile host into a rustls `ServerName` (DNS name or IP address).
pub(crate) fn server_name(host: &str) -> AppResult<ServerName<'static>> {
    ServerName::try_from(host.to_owned()).map_err(|error| {
        AppError::InvalidInput(format!("invalid TLS server name '{host}': {error}"))
    })
}

/// Certificate verifier for `TlsMode::Preferred` without a custom CA. It skips
/// chain and hostname validation (matching libpq `sslmode=prefer`) while still
/// checking the TLS handshake signature.
#[derive(Debug)]
struct NoCertificateVerification {
    algs: WebPkiSupportedAlgorithms,
}

impl NoCertificateVerification {
    fn new(provider: &CryptoProvider) -> Self {
        Self {
            algs: provider.signature_verification_algorithms,
        }
    }
}

impl ServerCertVerifier for NoCertificateVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_provider_prefers_post_quantum_key_exchange() {
        let provider = ensure_crypto_provider();
        assert_eq!(
            provider.kx_groups.first().map(|group| group.name()),
            Some(rustls::NamedGroup::X25519MLKEM768)
        );
        let default = CryptoProvider::get_default().expect("default crypto provider installed");
        assert_eq!(
            default.kx_groups.first().map(|group| group.name()),
            Some(rustls::NamedGroup::X25519MLKEM768)
        );
    }

    #[test]
    fn preferred_and_required_configs_build_and_validate_ca_inputs() {
        assert!(build_client_config(&TlsMode::Preferred, None).is_ok());
        #[cfg(not(target_os = "android"))]
        assert!(build_client_config(&TlsMode::Required, None).is_ok());

        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.pem");
        let err =
            build_client_config(&TlsMode::Required, Some(missing.to_str().unwrap())).unwrap_err();
        assert!(err.to_string().contains("could not read CA certificate"));

        let empty = dir.path().join("empty.pem");
        std::fs::write(&empty, b"").unwrap();
        let err =
            build_client_config(&TlsMode::Required, Some(empty.to_str().unwrap())).unwrap_err();
        assert!(
            err.to_string()
                .contains("CA bundle contains no certificates")
        );

        let key = dir.path().join("key.pem");
        std::fs::write(
            &key,
            b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
        )
        .unwrap();
        let err = build_client_config(&TlsMode::Required, Some(key.to_str().unwrap())).unwrap_err();
        assert!(
            err.to_string()
                .contains("CA bundle must contain certificates only")
        );
    }
}
