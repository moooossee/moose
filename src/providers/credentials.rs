use crate::i18n::{gettext, gettext_f};

use super::{CustomAuthentication, Provider};
use crate::{
    APPLICATION_ID,
    error::{MooseError, Result},
};
use oo7::{Keyring, Secret};
use std::{borrow::Cow, collections::HashMap};
use zeroize::Zeroizing;

static STORE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[derive(Debug)]
pub struct ApiKey(Secret);

impl ApiKey {
    pub fn new(value: String) -> Result<Self> {
        let value = Zeroizing::new(value);
        validate(value.as_bytes())?;
        Ok(Self(Secret::text(value.as_str())))
    }

    pub fn header(&self, bearer: bool) -> Result<reqwest::header::HeaderValue> {
        let bytes = self.0.as_bytes();
        validate(bytes)?;
        let value = if bearer {
            let mut value = Zeroizing::new(b"Bearer ".to_vec());
            value.extend_from_slice(bytes);
            reqwest::header::HeaderValue::from_bytes(&value)
        } else {
            reqwest::header::HeaderValue::from_bytes(bytes)
        };
        let mut value = value.map_err(|_| MooseError::InvalidApiKey)?;
        value.set_sensitive(true);
        Ok(value)
    }
}

fn validate(value: &[u8]) -> Result<()> {
    if !(1..=8192).contains(&value.len()) || !value.iter().all(|b| b.is_ascii_graphic()) {
        return Err(MooseError::InvalidApiKey);
    }
    Ok(())
}

fn attributes(provider: &Provider) -> Result<HashMap<&str, Cow<'_, str>>> {
    provider.kind.validate_url(&provider.base_url)?;
    if !provider.kind.requires_key() {
        return Err(MooseError::InvalidProviderUrl);
    }
    let mut attributes = HashMap::from([
        ("application", Cow::Borrowed(APPLICATION_ID)),
        ("provider-id", Cow::Borrowed(provider.id.as_str())),
        ("provider-kind", Cow::Borrowed(provider.kind.as_str())),
        (
            "destination",
            match &provider.ca_certificate {
                Some(certificate) => Cow::Owned(certificate.scoped_destination(&provider.base_url)),
                None => Cow::Borrowed(provider.base_url.as_str()),
            },
        ),
    ]);
    if let Some(config) = &provider.custom_config {
        attributes.insert("protocol", Cow::Borrowed(config.protocol.as_str()));
        let authentication = match &config.authentication {
            CustomAuthentication::Bearer => "bearer",
            CustomAuthentication::Header(name) => {
                attributes.insert("header", Cow::Borrowed(name.as_str()));
                "header"
            }
            CustomAuthentication::None => "none",
        };
        attributes.insert("authentication", Cow::Borrowed(authentication));
    }
    Ok(attributes)
}
async fn open() -> Result<Keyring> {
    let keyring = if oo7::ashpd::is_sandboxed() {
        let keyring = Keyring::new()
            .await
            .map_err(|_| MooseError::CredentialStoreUnavailable)?;
        if !matches!(keyring, Keyring::File(_)) {
            return Err(MooseError::CredentialStoreUnavailable);
        }
        keyring
    } else {
        let service = oo7::dbus::Service::encrypted()
            .await
            .map_err(|_| MooseError::CredentialStoreUnavailable)?;
        Keyring::DBus(
            service
                .default_collection()
                .await
                .map_err(|_| MooseError::CredentialStoreUnavailable)?,
        )
    };
    keyring
        .unlock()
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)?;
    Ok(keyring)
}

pub async fn save(provider: &Provider, key: &ApiKey) -> Result<()> {
    let attributes = attributes(provider)?;
    let _guard = STORE_LOCK.lock().await;
    let keyring = open().await?;
    keyring
        .create_item(
            &gettext_f(
                "Moose · {arg1} API key",
                &[("arg1", &(provider.name).to_string())],
            ),
            &attributes,
            key.0.clone(),
            true,
        )
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)
}

pub async fn load(provider: &Provider) -> Result<ApiKey> {
    let attributes = attributes(provider)?;
    let _guard = STORE_LOCK.lock().await;
    let keyring = open().await?;
    let items = keyring
        .search_items(&attributes)
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)?;
    let item = items.first().ok_or(MooseError::MissingApiKey)?;
    let secret = item
        .secret()
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)?;
    validate(secret.as_bytes())?;
    Ok(ApiKey(secret))
}

pub async fn delete(provider: &Provider) -> Result<()> {
    let attributes = attributes(provider)?;
    let _guard = STORE_LOCK.lock().await;
    open()
        .await?
        .delete(&attributes)
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)
}

fn web_attributes() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("application", APPLICATION_ID),
        ("purpose", "web-search"),
        ("destination", "https://api.search.brave.com"),
    ])
}

pub async fn save_web_key(key: &ApiKey) -> Result<()> {
    let _guard = STORE_LOCK.lock().await;
    open()
        .await?
        .create_item(
            &gettext("Moose · Brave Search API key"),
            &web_attributes(),
            key.0.clone(),
            true,
        )
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)
}

pub async fn load_web_key() -> Result<ApiKey> {
    let _guard = STORE_LOCK.lock().await;
    let keyring = open().await?;
    let items = keyring
        .search_items(&web_attributes())
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)?;
    let secret = items
        .first()
        .ok_or(MooseError::MissingApiKey)?
        .secret()
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)?;
    validate(secret.as_bytes())?;
    Ok(ApiKey(secret))
}

pub async fn delete_web_key() -> Result<()> {
    let _guard = STORE_LOCK.lock().await;
    open()
        .await?
        .delete(&web_attributes())
        .await
        .map_err(|_| MooseError::CredentialStoreUnavailable)
}
