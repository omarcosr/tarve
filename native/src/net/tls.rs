//! The TLS link: rustls with the bundled roots (webpki-roots) and, for a certificate they do not
//! know (an enterprise's own CA, a proxy that inspects TLS), the system's certificate store: on
//! Windows CryptoAPI's chain engine over the user's and the machine's stores, enterprise and group
//! policy roots included; on Linux the system's CA bundle (`SSL_CERT_FILE`/`SSL_CERT_DIR` when
//! set). The system's verifier is made for the first such certificate, so connections the bundled
//! roots verify cost what they did. macOS and Android trust the bundled roots only.
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore,
    SignatureScheme, StreamOwned,
};
use std::fmt;
use std::io::{Read, Write};
use std::sync::{Arc, OnceLock};
use ureq::Error;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, Transport,
    TransportAdapter,
};

/// Makes the system's verifier, if this platform has one.
pub(super) type System =
    Box<dyn Fn(Arc<CryptoProvider>) -> Option<Arc<dyn ServerCertVerifier>> + Send + Sync>;

/// The settings every agent shares, and with them resumed sessions.
pub(super) fn shared() -> Arc<ClientConfig> {
    static SHARED: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    SHARED.get_or_init(|| config(Box::new(system))).clone()
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(super) fn system(provider: Arc<CryptoProvider>) -> Option<Arc<dyn ServerCertVerifier>> {
    rustls_platform_verifier::Verifier::new(provider)
        .ok()
        .map(|verifier| Arc::new(verifier) as Arc<dyn ServerCertVerifier>)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn system(_: Arc<CryptoProvider>) -> Option<Arc<dyn ServerCertVerifier>> {
    None
}

pub(super) fn config(system: System) -> Arc<ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let bundled = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .expect("the bundled roots make a verifier");
    let verifier = Verifier {
        bundled,
        system: OnceLock::new(),
        make_system: system,
        provider: provider.clone(),
    };
    Arc::new(
        ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .expect("ring serves TLS 1.2 and 1.3")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth(),
    )
}

/// Trusts what the bundled roots or the system's store trust.
struct Verifier {
    bundled: Arc<WebPkiServerVerifier>,
    system: OnceLock<Option<Arc<dyn ServerCertVerifier>>>,
    make_system: System,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Verifier")
            .field("system", &self.system.get())
            .finish_non_exhaustive()
    }
}

impl Verifier {
    fn system(&self) -> Option<&Arc<dyn ServerCertVerifier>> {
        self.system
            .get_or_init(|| (self.make_system)(self.provider.clone()))
            .as_ref()
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let bundled = self.bundled.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        );
        if matches!(
            bundled,
            Err(rustls::Error::InvalidCertificate(
                CertificateError::UnknownIssuer
            ))
        ) && let Some(system) = self.system()
        {
            return system.verify_server_cert(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                now,
            );
        }
        bundled
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.bundled.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.bundled.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.bundled.supported_verify_schemes()
    }
}

/// Wraps an `https://` connection (to the host, or to an HTTPS proxy) in TLS, with the given
/// settings or `shared()`'s, made with the first such connection: plain HTTP needs none.
#[derive(Clone, Debug)]
pub(super) struct Tls(pub(super) Option<Arc<ClientConfig>>);

impl<In: Transport> Connector<In> for Tls {
    type Out = Either<In, TlsTransport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, Error> {
        let Some(transport) = chained else {
            return Ok(None);
        };
        if !details.needs_tls() || transport.is_tls() {
            return Ok(Some(Either::A(transport)));
        }
        let host = details.uri.host().unwrap_or_default();
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        let name = ServerName::try_from(host)
            .map_err(|_| Error::Tls("invalid server name"))?
            .to_owned();
        let config = self.0.clone().unwrap_or_else(shared);
        let mut connection = ClientConnection::new(config, name)?;
        let mut socket = TransportAdapter::new(transport.boxed(), details.current_time.clone());
        socket.set_timeout(details.timeout);
        connection.complete_io(&mut socket)?;
        Ok(Some(Either::B(TlsTransport {
            buffers: LazyBuffers::new(
                details.config.input_buffer_size(),
                details.config.output_buffer_size(),
            ),
            stream: StreamOwned::new(connection, socket),
        })))
    }
}

pub(super) struct TlsTransport {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl fmt::Debug for TlsTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsTransport")
            .field("chained", &self.stream.sock.inner())
            .finish()
    }
}

impl Transport for TlsTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.stream.get_mut().set_timeout(timeout);
        self.stream.write_all(&self.buffers.output()[..amount])?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        self.stream.get_mut().set_timeout(timeout);
        let amount = self.stream.read(self.buffers.input_append_buf())?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.get_mut().get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}
