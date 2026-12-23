use crate::i18n::gettext;

use std::rc::Rc;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{
    core::utc_now,
    error::{MooseError, Result},
    providers::{
        NewProvider, Provider, ProviderCaCertificate, ProviderKind, ProviderUpdate,
        policy::destination, validate_provider_name,
    },
};

#[derive(Clone)]
pub struct ProviderRepository {
    pub(super) connection: Rc<Connection>,
}

impl ProviderRepository {
    pub fn new(connection: Rc<Connection>) -> Self {
        Self { connection }
    }

    pub fn list(&self) -> Result<Vec<Provider>> {
        let mut statement = self.connection.prepare(
            "SELECT id, kind, name, base_url, is_managed, is_default, created_at, updated_at, custom_config, ca_certificate
             FROM providers
             ORDER BY is_default DESC, updated_at DESC, name ASC",
        )?;
        let providers = statement
            .query_map([], provider_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(providers)
    }

    pub fn get(&self, id: &str) -> Result<Option<Provider>> {
        self.connection
            .query_row(
                "SELECT id, kind, name, base_url, is_managed, is_default, created_at, updated_at, custom_config, ca_certificate
                 FROM providers
                 WHERE id = ?1",
                params![id],
                provider_from_row,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn default_provider(&self) -> Result<Option<Provider>> {
        self.connection
            .query_row(
                "SELECT id, kind, name, base_url, is_managed, is_default, created_at, updated_at, custom_config, ca_certificate
                 FROM providers
                 WHERE is_default = 1
                 LIMIT 1",
                [],
                provider_from_row,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn managed_provider(&self) -> Result<Option<Provider>> {
        self.connection
            .query_row(
                "SELECT id, kind, name, base_url, is_managed, is_default, created_at, updated_at, custom_config, ca_certificate
                 FROM providers
                 WHERE is_managed = 1
                 ORDER BY is_default DESC, updated_at DESC
                 LIMIT 1",
                [],
                provider_from_row,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn ensure_managed_provider(&self) -> Result<Provider> {
        if let Some(provider) = self.managed_provider()? {
            return Ok(provider);
        }

        self.create(NewProvider::managed_ollama(
            self.default_provider()?.is_none(),
        ))
    }

    pub fn ensure_default_provider(&self) -> Result<Option<Provider>> {
        if let Some(provider) = self.default_provider()? {
            return Ok(Some(provider));
        }

        if let Some(provider) = self.list()?.into_iter().next() {
            self.set_default(&provider.id)?;
            return self.get(&provider.id).map(|provider| {
                Some(provider.expect("provider exists immediately after setting default"))
            });
        }

        Ok(None)
    }

    pub fn create(&self, new_provider: NewProvider) -> Result<Provider> {
        let provider = new_provider.into_provider()?;
        self.insert(provider)
    }

    pub(crate) fn insert(&self, provider: Provider) -> Result<Provider> {
        provider.validate_configuration()?;
        let custom_config = provider
            .custom_config
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        if provider.is_default {
            self.connection
                .execute("UPDATE providers SET is_default = 0", [])?;
        }

        self.connection.execute(
            "INSERT INTO providers (
                id, kind, name, base_url, is_managed, is_default, created_at, updated_at, custom_config, ca_certificate
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                provider.id,
                provider.kind.as_str(),
                provider.name,
                provider.base_url,
                provider.is_managed,
                provider.is_default,
                provider.created_at,
                provider.updated_at,
                custom_config,
                provider.ca_certificate.as_ref().map(ProviderCaCertificate::der),
            ],
        )?;

        self.get(&provider.id)
            .map(|provider| provider.expect("provider exists immediately after insert"))
    }

    pub fn update(&self, update: ProviderUpdate) -> Result<Provider> {
        let current = self
            .get(&update.id)?
            .ok_or(MooseError::ProviderNotConfigured)?;
        self.update_if_current(&current, update)
    }

    pub(crate) fn update_if_current(
        &self,
        expected: &Provider,
        update: ProviderUpdate,
    ) -> Result<Provider> {
        let provider = update.apply_to(expected)?;
        let transaction = self.connection.unchecked_transaction()?;
        if self.get(&provider.id)?.as_ref() != Some(expected) {
            return Err(MooseError::ProviderRequest(gettext(
                "The provider changed. Reopen its settings and try again.",
            )));
        }
        if destination(expected) != destination(&provider) {
            self.clear_remote_permissions(&provider.id)?;
        }

        if provider.is_default {
            self.connection
                .execute("UPDATE providers SET is_default = 0", [])?;
        }

        self.connection.execute(
            "UPDATE providers
             SET name = ?1, base_url = ?2, is_default = ?3, updated_at = ?4, ca_certificate = ?5
             WHERE id = ?6",
            params![
                provider.name,
                provider.base_url,
                provider.is_default,
                utc_now(),
                provider
                    .ca_certificate
                    .as_ref()
                    .map(ProviderCaCertificate::der),
                provider.id,
            ],
        )?;

        let provider = self
            .get(&provider.id)?
            .expect("provider exists immediately after update");
        transaction.commit()?;
        Ok(provider)
    }

    pub fn update_custom(&self, expected: &Provider, mut provider: Provider) -> Result<Provider> {
        if expected.kind != ProviderKind::Custom
            || provider.kind != ProviderKind::Custom
            || provider.id != expected.id
        {
            return Err(crate::error::MooseError::ProviderRequest(gettext(
                "Only custom providers can be configured here.",
            )));
        }
        provider.name = validate_provider_name(&provider.name)?;
        provider.base_url = provider.kind.validate_url(&provider.base_url)?;
        provider.validate_configuration()?;
        let config = serde_json::to_string(&provider.custom_config)?;
        let transaction = self.connection.unchecked_transaction()?;
        let current = self
            .get(&provider.id)?
            .ok_or(crate::error::MooseError::ProviderNotConfigured)?;
        if current != *expected {
            return Err(crate::error::MooseError::ProviderRequest(gettext(
                "The provider changed. Reopen its settings and try again.",
            )));
        }
        if destination(&current) != destination(&provider) {
            self.clear_remote_permissions(&provider.id)?;
        }
        self.connection.execute(
            "UPDATE providers SET name = ?1, base_url = ?2, custom_config = ?3, updated_at = ?4, ca_certificate = ?5 WHERE id = ?6",
            params![
                provider.name,
                provider.base_url,
                config,
                utc_now(),
                provider.ca_certificate.as_ref().map(ProviderCaCertificate::der),
                provider.id,
            ],
        )?;
        let provider = self
            .get(&provider.id)?
            .ok_or(crate::error::MooseError::ProviderNotConfigured)?;
        transaction.commit()?;
        Ok(provider)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM providers WHERE id = ?1", params![id])?;

        if self.default_provider()?.is_none()
            && let Some(provider) = self.list()?.into_iter().next()
        {
            self.set_default(&provider.id)?;
        }

        Ok(())
    }

    pub fn set_default(&self, id: &str) -> Result<()> {
        let timestamp = utc_now();
        self.connection
            .execute("UPDATE providers SET is_default = 0", [])?;
        self.connection.execute(
            "UPDATE providers SET is_default = 1, updated_at = ?1 WHERE id = ?2",
            params![timestamp, id],
        )?;
        Ok(())
    }
}

fn provider_from_row(row: &Row<'_>) -> rusqlite::Result<Provider> {
    let kind: String = row.get(1)?;
    let is_managed: bool = row.get(4)?;
    let is_default: bool = row.get(5)?;
    let custom_config: Option<String> = row.get(8)?;
    let custom_config = custom_config
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                8,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;

    Ok(Provider {
        id: row.get(0)?,
        kind: kind.parse::<ProviderKind>().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        name: row.get(2)?,
        base_url: row.get(3)?,
        is_managed,
        is_default,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        custom_config,
        ca_certificate: row
            .get::<_, Option<Vec<u8>>>(9)?
            .map(ProviderCaCertificate::from_der)
            .transpose()
            .map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    9,
                    rusqlite::types::Type::Blob,
                    Box::new(error),
                )
            })?,
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::{
        providers::{NewProvider, ProviderKind, ProviderUpdate},
        storage::{ProviderRepository, open_in_memory_database},
    };

    #[test]
    fn provider_repository_keeps_clean_database_without_default_provider() {
        let connection = Rc::new(open_in_memory_database().unwrap());
        let repository = ProviderRepository::new(connection);

        let provider = repository.ensure_default_provider().unwrap();

        assert!(provider.is_none());
        assert!(repository.list().unwrap().is_empty());
    }

    #[test]
    fn provider_repository_updates_default_provider() {
        let connection = Rc::new(open_in_memory_database().unwrap());
        let repository = ProviderRepository::new(connection);
        let first = repository.create(NewProvider::local_ollama(true)).unwrap();
        let second = repository
            .create(NewProvider {
                kind: ProviderKind::Ollama,
                name: "Remote Ollama".to_string(),
                base_url: "https://192.168.1.20:11434/api".to_string(),
                is_managed: false,
                is_default: false,
            })
            .unwrap();

        let updated = repository
            .update(ProviderUpdate {
                id: second.id.clone(),
                name: "Workstation Ollama".to_string(),
                base_url: "https://192.168.1.21:11434/api".to_string(),
                is_default: true,
                ca_certificate: None,
            })
            .unwrap();
        let first = repository.get(&first.id).unwrap().unwrap();

        assert_eq!(updated.name, "Workstation Ollama");
        assert!(updated.is_default);
        assert!(!first.is_default);
    }

    #[test]
    fn provider_repository_deletes_provider() {
        let connection = Rc::new(open_in_memory_database().unwrap());
        let repository = ProviderRepository::new(connection);
        let provider = repository.create(NewProvider::local_ollama(true)).unwrap();

        repository.delete(&provider.id).unwrap();

        assert!(repository.list().unwrap().is_empty());
    }
}
