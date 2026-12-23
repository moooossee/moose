use std::{error::Error, io};

use reqwest::{Certificate as HttpCertificate, ClientBuilder};
use rustls::CertificateError;
use sha2::{Digest, Sha256};
use x509_cert::{
    Certificate,
    der::{Decode, pem},
    ext::pkix::{BasicConstraints, KeyUsage},
};

use crate::{
    error::{MooseError, Result},
    i18n::gettext,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderCaCertificate(Vec<u8>);

impl ProviderCaCertificate {
    pub(crate) const MAX_BYTES: usize = 64 * 1024;

    pub fn from_file(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > Self::MAX_BYTES {
            return Err(MooseError::ProviderRequest(gettext(
                "The CA certificate file is too large.",
            )));
        }
        let trimmed = bytes.trim_ascii();
        let der = if trimmed.starts_with(b"-----BEGIN ") {
            let (label, der) = pem::decode_vec(trimmed).map_err(|_| invalid_certificate())?;
            if label != "CERTIFICATE" {
                return Err(invalid_certificate());
            }
            der
        } else {
            bytes.to_vec()
        };
        Self::from_der(der)
    }

    pub(crate) fn from_der(der: Vec<u8>) -> Result<Self> {
        if der.len() > Self::MAX_BYTES {
            return Err(invalid_certificate());
        }
        let certificate = Certificate::from_der(&der).map_err(|_| invalid_certificate())?;
        Self::validate(&certificate)?;
        Ok(Self(der))
    }

    fn validate(certificate: &Certificate) -> Result<()> {
        let certificate = certificate.tbs_certificate();
        let constraints = certificate
            .get_extension::<BasicConstraints>()
            .map_err(|_| invalid_certificate())?;
        let key_usage = certificate
            .get_extension::<KeyUsage>()
            .map_err(|_| invalid_certificate())?;
        if !constraints.is_some_and(|(_, constraints)| constraints.ca)
            || key_usage.is_some_and(|(_, key_usage)| !key_usage.key_cert_sign())
        {
            return Err(MooseError::ProviderRequest(gettext(
                "Choose the public certificate of the authority that issued the server certificate.",
            )));
        }
        Ok(())
    }

    pub(crate) fn der(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn fingerprint(&self) -> String {
        Sha256::digest(self.der())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub(super) fn scoped_destination(&self, destination: &str) -> String {
        format!("ca-sha256:{}|{destination}", self.fingerprint())
    }

    pub(crate) fn configure_client(&self, builder: ClientBuilder) -> Result<ClientBuilder> {
        Ok(builder
            .use_rustls_tls()
            .https_only(true)
            .tls_built_in_root_certs(false)
            .add_root_certificate(HttpCertificate::from_der(self.der())?))
    }
}

pub(crate) fn certificate_error(error: &reqwest::Error) -> Option<MooseError> {
    let mut cause: &(dyn Error + 'static) = error;
    loop {
        if let Some(rustls::Error::InvalidCertificate(reason)) = cause.downcast_ref() {
            let message = match reason {
                CertificateError::UnknownIssuer => gettext(
                    "The server certificate is not trusted. Check the server's certificate chain.",
                ),
                CertificateError::NotValidForName
                | CertificateError::NotValidForNameContext { .. } => gettext(
                    "The server certificate does not match the name or IP address in the connection URL.",
                ),
                CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                    gettext("The server certificate has expired.")
                }
                CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                    gettext("The server certificate is not yet valid.")
                }
                _ => gettext("The server certificate could not be verified."),
            };
            return Some(MooseError::ProviderRequest(message));
        }
        cause = cause
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
            .map(|source| source as &dyn Error)
            .or_else(|| cause.source())?;
    }
}

fn invalid_certificate() -> MooseError {
    MooseError::ProviderRequest(gettext(
        "Choose a single CA certificate in PEM or DER format.",
    ))
}
