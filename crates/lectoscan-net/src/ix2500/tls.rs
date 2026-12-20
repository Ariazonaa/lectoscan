//! TLS to the iX2500 with the scanner's key pinned on first use (snapctl `docs/protocol.md`
//! section 3.1; the verifier follows snapctl `src/transport/tls.rs`, MIT, commit `5153f31`).
//!
//! The scanner's certificate comes from a CA nobody has, carries no subjectAltName and is
//! reached by IP address, so the usual checks cannot work. Instead the SHA-256 of the leaf's
//! SubjectPublicKeyInfo is pinned per scanner (like SSH's known_hosts): names, dates and the
//! chain are ignored, but the handshake signature is still checked against the presented key,
//! so the peer proves it holds the key. A different key is refused, never taken silently.

use std::sync::{Arc, Mutex};

use rustls::DigitallySignedStruct;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};

/// SHA-256 of a SubjectPublicKeyInfo.
pub type Pin = [u8; 32];

/// ring, as the rest of the app uses it; rustls marks it deprecated only because it lacks the
/// post-quantum key exchange, which the scanner does not offer anyway (X25519 and the P curves,
/// protocol section 3).
#[allow(deprecated)]
pub(crate) fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// One DER element at the start of `b`: (tag, header length, content length).
fn der_head(b: &[u8]) -> Option<(u8, usize, usize)> {
    let tag = *b.first()?;
    let first = *b.get(1)?;
    if first < 0x80 {
        return Some((tag, 2, usize::from(first)));
    }
    let n = usize::from(first & 0x7F);
    if n == 0 || n > 4 {
        return None;
    }
    let mut len = 0usize;
    for i in 0..n {
        len = (len << 8) | usize::from(*b.get(2 + i)?);
    }
    Some((tag, 2 + n, len))
}

/// The content of the SEQUENCE at the start of `b`.
fn sequence(b: &[u8]) -> Option<&[u8]> {
    let (tag, head, len) = der_head(b)?;
    (tag == 0x30).then_some(())?;
    b.get(head..head + len)
}

/// The DER element at the start of `b`, whole, and what follows it.
fn element(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let (_, head, len) = der_head(b)?;
    let end = head.checked_add(len)?;
    Some((b.get(..end)?, b.get(end..)?))
}

/// The SubjectPublicKeyInfo of a DER certificate, as its DER bytes: Certificate is a
/// SEQUENCE of tbsCertificate, ...; tbsCertificate holds an optional `[0]` version, the serial
/// number, the signature algorithm, issuer, validity, subject, then the key (RFC 5280 4.1).
pub fn spki(cert: &[u8]) -> Option<&[u8]> {
    let tbs = sequence(sequence(cert)?)?;
    let mut rest = tbs;
    if rest.first() == Some(&0xA0) {
        rest = element(rest)?.1;
    }
    for _ in 0..5 {
        rest = element(rest)?.1; // serial, signature, issuer, validity, subject
    }
    let (key, _) = element(rest)?;
    (key.first() == Some(&0x30)).then_some(key)
}

/// The pin of a DER certificate: SHA-256 of its SubjectPublicKeyInfo.
pub fn pin_of(cert: &[u8]) -> Option<Pin> {
    Some(Sha256::digest(spki(cert)?).into())
}

/// SHA-256 of the whole certificate, shown next to the pin.
pub fn cert_hash(cert: &[u8]) -> Pin {
    Sha256::digest(cert).into()
}

/// What the verifier accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinPolicy {
    /// Only this key.
    Pinned(Pin),
    /// Any key; the presented certificate is recorded (pairing and identifying, before any
    /// secret is sent).
    Capture,
}

/// A rustls verifier for one connection, implementing [`PinPolicy`].
#[derive(Debug)]
pub(crate) struct PinnedVerifier {
    policy: PinPolicy,
    provider: Arc<CryptoProvider>,
    presented: Mutex<Option<Vec<u8>>>,
    mismatch: Mutex<Option<(Pin, Pin)>>,
}

impl PinnedVerifier {
    pub(crate) fn new(policy: PinPolicy) -> PinnedVerifier {
        PinnedVerifier {
            policy,
            provider: provider(),
            presented: Mutex::new(None),
            mismatch: Mutex::new(None),
        }
    }

    /// The certificate the scanner presented, DER.
    pub(crate) fn presented(&self) -> Option<Vec<u8>> {
        self.presented
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// `(pinned, presented)` when the handshake was refused for its key.
    pub(crate) fn mismatch(&self) -> Option<(Pin, Pin)> {
        *self.mismatch.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.presented.lock().unwrap_or_else(|p| p.into_inner()) = Some(end_entity.to_vec());
        let presented = pin_of(end_entity.as_ref()).ok_or(rustls::Error::InvalidCertificate(
            rustls::CertificateError::BadEncoding,
        ))?;
        match self.policy {
            PinPolicy::Capture => Ok(ServerCertVerified::assertion()),
            PinPolicy::Pinned(pin) if pin == presented => Ok(ServerCertVerified::assertion()),
            PinPolicy::Pinned(pin) => {
                *self.mismatch.lock().unwrap_or_else(|p| p.into_inner()) = Some((pin, presented));
                Err(rustls::Error::InvalidCertificate(
                    rustls::CertificateError::ApplicationVerificationFailure,
                ))
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// The client configuration: TLS 1.3 and 1.2, ALPN `http/1.1` only (the scanner ends the
/// handshake when offered only `h2`, protocol section 3), no SNI, no client certificate.
pub(crate) fn client_config(verifier: Arc<PinnedVerifier>) -> Arc<rustls::ClientConfig> {
    let mut config = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .expect("ring supports TLS 1.2 and 1.3")
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.enable_sni = false;
    Arc::new(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_long_der_lengths() {
        assert_eq!(der_head(&[0x30, 0x03, 1, 2, 3]), Some((0x30, 2, 3)));
        assert_eq!(der_head(&[0x30, 0x82, 0x01, 0x00]), Some((0x30, 4, 256)));
        assert_eq!(der_head(&[0x30, 0x80]), None);
        assert_eq!(der_head(&[0x30]), None);
    }

    #[test]
    fn garbage_has_no_key() {
        assert_eq!(spki(b"not a certificate"), None);
        assert_eq!(spki(&[0x30, 0x02, 0x30, 0x00]), None);
        assert_eq!(pin_of(&[]), None);
    }
}
