use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use futures_util::StreamExt;
use reqwest::{Client, Response, StatusCode, redirect::Policy};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{
    core::{hex_digest, new_id},
    error::Result,
    i18n::gettext,
};

use super::{Component, Model, ModelFile, Operation, Recipe, check_disk_space, error};

const MAX_MODEL_DATA_BYTES: u64 = 32 * 1024;

#[derive(Clone)]
pub(crate) struct Catalog(PathBuf);

impl Catalog {
    pub(crate) fn new(data: &Path) -> Self {
        Self(data.join("image-models"))
    }

    pub(crate) fn list(&self) -> Result<Vec<Model>> {
        let entries = match fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut models = Vec::new();
        for entry in entries {
            let entry = entry?;
            let id = entry.file_name();
            if let Some(id) = id.to_str()
                && uuid::Uuid::parse_str(id).is_ok()
                && entry.file_type()?.is_dir()
                && let Ok(model) = self.load(id)
            {
                models.push(model);
            }
        }
        models.sort_by_cached_key(|model| (model.name.to_lowercase(), model.id.clone()));
        Ok(models)
    }

    pub(crate) fn load(&self, id: &str) -> Result<Model> {
        let directory = self.directory(id)?;
        let mut data = Vec::new();
        fs::File::open(directory.join("model.json"))?
            .take(MAX_MODEL_DATA_BYTES)
            .read_to_end(&mut data)?;
        let model: Model = serde_json::from_slice(&data)?;
        if model.id != id
            || model
                .files
                .iter()
                .any(|file| extension(&file.name).is_none())
        {
            return Err(error(gettext("This image model is damaged.")));
        }
        Ok(model)
    }

    pub(crate) fn files(&self, model: &Model) -> Result<Vec<(Component, PathBuf)>> {
        let directory = self.directory(&model.id)?;
        model
            .files
            .iter()
            .map(|file| {
                let path = directory.join(stored_name(file)?);
                if !fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() == file.bytes)
                {
                    return Err(error(gettext("A file is missing from this image model.")));
                }
                Ok((file.component, path))
            })
            .collect()
    }

    pub(crate) async fn install(
        &self,
        recipe: &Recipe,
        operation: &Operation,
        progress: impl Fn(u64, u64),
    ) -> Result<()> {
        operation.check()?;
        tokio::fs::create_dir_all(&self.0).await?;
        check_disk_space(&self.0, recipe.size())?;
        let model = recipe.model();
        let directory = self.directory(&model.id)?;
        let staging = self.0.join(format!(".install-{}", model.id));
        tokio::fs::create_dir(&staging).await?;
        let result = self
            .write_files(&staging, &model, recipe, operation, progress)
            .await;
        match result {
            Ok(()) => {
                if let Err(error) = tokio::fs::rename(&staging, directory).await {
                    let _ = tokio::fs::remove_dir_all(&staging).await;
                    return Err(error.into());
                }
            }
            Err(error) => {
                let _ = tokio::fs::remove_dir_all(&staging).await;
                return Err(error);
            }
        }
        Ok(())
    }

    async fn write_files(
        &self,
        directory: &Path,
        model: &Model,
        recipe: &Recipe,
        operation: &Operation,
        progress: impl Fn(u64, u64),
    ) -> Result<()> {
        let client = http_client(|host| {
            host == "huggingface.co"
                || host == "hf.co"
                || host.ends_with(".huggingface.co")
                || host.ends_with(".hf.co")
        })?;
        let total = recipe.size();
        let mut written = 0;

        for (source, file) in recipe.files.iter().zip(&model.files) {
            let target = directory.join(stored_name(file)?);
            download_file(
                &client,
                &target,
                source.url,
                file.bytes,
                source.sha256,
                operation,
                |received| progress(written + received, total),
            )
            .await?;
            written += file.bytes;
            validate_weights(&target, file).await?;
        }
        operation.check()?;
        tokio::fs::write(directory.join("model.json"), serde_json::to_vec(model)?).await?;
        Ok(())
    }

    pub(crate) async fn remove(&self, id: &str) -> Result<()> {
        let directory = self.directory(id)?;
        let trash = self.0.join(format!(".remove-{}", new_id()));
        tokio::fs::rename(&directory, &trash).await?;
        tokio::fs::remove_dir_all(trash).await?;
        Ok(())
    }

    fn directory(&self, id: &str) -> Result<PathBuf> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(error(gettext("Invalid image model.")));
        }
        Ok(self.0.join(id))
    }
}

pub(super) fn http_client(
    trusted_host: impl Fn(&str) -> bool + Send + Sync + 'static,
) -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .referer(false)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(45))
        .redirect(Policy::custom(move |attempt| {
            if attempt.url().host_str().is_some_and(&trusted_host) && attempt.previous().len() < 8 {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()?)
}

pub(super) async fn download_file(
    client: &Client,
    path: &Path,
    url: &str,
    size: u64,
    sha256: &str,
    operation: &Operation,
    progress: impl Fn(u64),
) -> Result<()> {
    let response = download_response(client, url, operation).await?;
    let changed = || error(gettext("A model file has changed size."));
    if response
        .content_length()
        .is_some_and(|length| length != size)
    {
        return Err(changed());
    }
    let mut output = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await?;
    let mut remaining = size;
    let mut hash = Sha256::new();
    let mut stream = response.bytes_stream();
    loop {
        let chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = operation.cancelled() => return operation.check(),
        };
        let Some(chunk) = chunk else { break };
        let chunk = chunk?;
        remaining = remaining
            .checked_sub(chunk.len() as u64)
            .ok_or_else(changed)?;
        hash.update(&chunk);
        output.write_all(&chunk).await?;
        progress(size - remaining);
    }
    if remaining != 0 {
        return Err(error(gettext("A model file is incomplete.")));
    }
    if hex_digest(hash.finalize().as_slice()) != sha256 {
        return Err(error(gettext(
            "A downloaded model file failed its integrity check.",
        )));
    }
    output.sync_all().await?;
    Ok(())
}

async fn download_response(client: &Client, url: &str, operation: &Operation) -> Result<Response> {
    operation.check()?;
    let request = client
        .get(url)
        .header(reqwest::header::ACCEPT_ENCODING, "identity");
    let response = tokio::select! {
        response = request.send() => response?,
        _ = operation.cancelled() => return Err(error(gettext("Operation cancelled."))),
    };
    match response.status() {
        StatusCode::OK => Ok(response),
        StatusCode::NOT_FOUND => Err(error(gettext("The model file is no longer available."))),
        _ => Err(error(gettext("The model file could not be downloaded."))),
    }
}

fn extension(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "ckpt" => Some("ckpt"),
        "gguf" => Some("gguf"),
        "safetensors" => Some("safetensors"),
        _ => None,
    }
}

fn stored_name(file: &ModelFile) -> Result<String> {
    let extension =
        extension(&file.name).ok_or_else(|| error(gettext("Unsupported weights format.")))?;
    Ok(format!(
        "{}.{extension}",
        file.component.flag().trim_start_matches('-')
    ))
}

async fn validate_weights(path: &Path, file: &ModelFile) -> Result<()> {
    let mut input = tokio::fs::File::open(path).await?;
    let mut header = [0; 9];
    input.read_exact(&mut header).await?;
    let valid = match extension(&file.name) {
        Some("ckpt") => &header[..4] == b"PK\x03\x04",
        Some("gguf") => &header[..4] == b"GGUF",
        Some("safetensors") => {
            let size = u64::from_le_bytes(header[..8].try_into().unwrap_or_default());
            (2..=100_000_000).contains(&size)
                && size < file.bytes.saturating_sub(8)
                && header[8] == b'{'
        }
        _ => false,
    };
    if !valid {
        return Err(error(gettext(
            "A file does not contain the expected model weights.",
        )));
    }
    Ok(())
}
