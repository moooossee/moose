use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use zip::ZipArchive;

use crate::{
    core::{hex_digest, new_id},
    error::Result,
    i18n::gettext,
};

use super::{Engine, Operation, check_disk_space, error};

const ENGINE_FILES: &[&str] = &[
    "sd-cli",
    "libstable-diffusion.so",
    "libggml.so.1",
    "libggml-base.so.1",
    "libggml-vulkan.so",
    "libggml-cpu-x64.so",
    "libggml-cpu-alderlake.so",
    "libggml-cpu-cannonlake.so",
    "libggml-cpu-cascadelake.so",
    "libggml-cpu-cooperlake.so",
    "libggml-cpu-haswell.so",
    "libggml-cpu-icelake.so",
    "libggml-cpu-ivybridge.so",
    "libggml-cpu-piledriver.so",
    "libggml-cpu-sandybridge.so",
    "libggml-cpu-sapphirerapids.so",
    "libggml-cpu-skylakex.so",
    "libggml-cpu-sse42.so",
    "libggml-cpu-zen4.so",
    "libsharpyuv.so.0",
    "libwebm.so",
    "libwebp.so.7",
    "libwebpdemux.so.2",
    "libwebpmux.so.3",
    "ggml.txt",
    "stable-diffusion.cpp.txt",
    "libwebm.txt",
    "libwebp.txt",
];
const MAX_PAYLOAD_FILES: usize = 128;
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;
const MAX_INSTALLED_BYTES: u64 = 256 * 1024 * 1024;
const ACTIVE_FILE: &str = "active.json";
const RELEASE_URL: &str = "https://github.com/leejet/stable-diffusion.cpp/releases/download";
const REQUIRED_FILES: &[&str] = &[
    "sd-cli",
    "libstable-diffusion.so",
    "libggml.so.1",
    "libggml-base.so.1",
    "libggml-vulkan.so",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct EnginePackage {
    pub version: String,
    pub bytes: u64,
    pub installed_bytes: Option<u64>,
    url: String,
    sha256: String,
}

#[derive(Clone, Copy)]
pub(crate) enum EngineProgress {
    Downloading(u64),
    Preparing,
    Checking,
}

impl EnginePackage {
    pub(crate) fn current() -> Option<Self> {
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            return None;
        }
        Some(Self {
            version: "master-1141-e637c7b".to_owned(),
            bytes: 44_035_900,
            installed_bytes: Some(113_007_372),
            url: format!(
                "{RELEASE_URL}/master-1141-e637c7b/sd-master-e637c7b-bin-Linux-Ubuntu-26.04-x86_64-vulkan.zip"
            ),
            sha256: "70c577cfe447f3550a93e3973cc67f635e2f2676b4ada9c92b2e2b52a90f6bbc".to_owned(),
        })
    }

    pub(crate) fn active(data: &Path) -> Option<Self> {
        Self::installed(data).filter(|package| package.binary(data).is_some())
    }

    pub(crate) fn installed(data: &Path) -> Option<Self> {
        let initial = Self::current()?;
        let root = engine_root(data);
        let mut bytes = Vec::new();
        let saved = File::open(root.join(ACTIVE_FILE))
            .and_then(|file| file.take(16 * 1024).read_to_end(&mut bytes))
            .ok()
            .and_then(|_| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(Self::valid);
        saved.or_else(|| root.join(&initial.version).is_dir().then_some(initial))
    }

    pub(super) fn binary(&self, data: &Path) -> Option<PathBuf> {
        let root = engine_root(data).join(&self.version);
        let binary = root.join("sd-cli");
        (REQUIRED_FILES
            .iter()
            .all(|name| fs::symlink_metadata(root.join(name)).is_ok_and(|info| info.is_file()))
            && super::engine::executable(&binary))
        .then_some(binary)
    }

    pub(crate) fn is_newer_than(&self, installed: &Self) -> bool {
        revision(&self.version)
            .zip(revision(&installed.version))
            .is_some_and(|((latest, _), (current, _))| latest > current)
    }

    pub(crate) async fn latest(operation: &Operation) -> Result<Option<Self>> {
        operation.check()?;
        if Self::current().is_none() {
            return Ok(None);
        }
        let client = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Moose")
            .build()?;
        let request = client
            .get("https://api.github.com/repos/leejet/stable-diffusion.cpp/releases/latest")
            .header(reqwest::header::ACCEPT, "application/vnd.github+json");
        let mut response = tokio::select! {
            response = request.send() => response?,
            _ = operation.cancelled() => return Ok(None),
        };
        if !response.status().is_success() {
            return Err(error(gettext(
                "GitHub could not check for image engine updates.",
            )));
        }
        let mut body = Vec::new();
        loop {
            let chunk = tokio::select! {
                chunk = response.chunk() => chunk?,
                _ = operation.cancelled() => return Ok(None),
            };
            let Some(chunk) = chunk else { break };
            if body.len().saturating_add(chunk.len()) > 1024 * 1024 {
                return Err(invalid_package());
            }
            body.extend_from_slice(&chunk);
        }
        let release: GitHubRelease = serde_json::from_slice(&body)?;
        if release.draft || release.prerelease || revision(&release.tag_name).is_none() {
            return Ok(None);
        }
        let mut compatible = release.assets.into_iter().filter_map(|asset| {
            let checksum = asset.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
            let package = Self {
                version: release.tag_name.clone(),
                bytes: asset.size,
                installed_bytes: None,
                sha256: checksum,
                url: asset.browser_download_url,
            };
            let url_name = package.url.rsplit('/').next()?;
            (url_name == asset.name && package.valid()).then_some(package)
        });
        Ok(compatible.next())
    }

    fn valid(&self) -> bool {
        let Some((_, commit)) = revision(&self.version) else {
            return false;
        };
        let base = format!(
            "{RELEASE_URL}/{}/sd-master-{commit}-bin-Linux-Ubuntu-",
            self.version
        );
        let Some(distribution) = self
            .url
            .strip_prefix(&base)
            .and_then(|suffix| suffix.strip_suffix("-x86_64-vulkan.zip"))
        else {
            return false;
        };
        (3..=15).contains(&distribution.len())
            && distribution
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
            && (1..=MAX_DOWNLOAD_BYTES).contains(&self.bytes)
            && self
                .installed_bytes
                .is_none_or(|bytes| (1..=MAX_INSTALLED_BYTES).contains(&bytes))
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    pub(crate) async fn install(
        &self,
        data: &Path,
        operation: &Operation,
        reinstall: bool,
        progress: impl Fn(EngineProgress) + Send + Sync + 'static,
    ) -> Result<()> {
        operation.check()?;
        if !self.valid() {
            return Err(invalid_package());
        }
        let root = engine_root(data);
        let lock = lock(&root)?;
        clean_staging(&root);
        let installed = Self::installed(data);
        if let Some(installed) = &installed {
            if !reinstall
                && (installed.is_newer_than(self)
                    || (installed.version == self.version && installed.binary(data).is_some()))
            {
                return Ok(());
            }
            if reinstall && installed.version != self.version {
                return Err(error(gettext(
                    "The installed image engine version has changed.",
                )));
            }
        }
        check_disk_space(
            &root,
            self.bytes + self.installed_bytes.unwrap_or(MAX_INSTALLED_BYTES),
        )?;
        let staging = Staging::new(&root)?;
        let archive = staging.path.join("package.zip");
        self.download(&archive, operation, &progress).await?;

        let target = root.join(&self.version);
        let operation = operation.clone();
        let mut package = self.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let (_lock, staging) = (lock, staging);
            operation.check()?;
            progress(EngineProgress::Preparing);
            let prepared = staging.path.join("engine");
            fs::create_dir(&prepared)?;
            let metadata = extract(&archive, &prepared, package.installed_bytes, &operation)?;
            package.installed_bytes = Some(metadata);
            progress(EngineProgress::Checking);
            Engine::probe_managed(&prepared.join("sd-cli"), &operation)?;
            operation.check()?;

            let activation = staging.path.join(ACTIVE_FILE);
            let mut file = File::create(&activation)?;
            file.write_all(&serde_json::to_vec(&package)?)?;
            file.sync_all()?;

            let previous = staging.path.join("previous");
            let had_previous = fs::symlink_metadata(&target).is_ok();
            if had_previous {
                let mut journal = File::create(staging.path.join("previous-version"))?;
                journal.write_all(package.version.as_bytes())?;
                journal.sync_all()?;
                File::open(&staging.path)?.sync_all()?;
                fs::rename(&target, &previous)?;
            }
            if let Err(error) = fs::rename(&prepared, &target) {
                if had_previous {
                    fs::rename(&previous, &target)?;
                }
                return Err(error.into());
            }
            if let Err(error) = fs::rename(activation, root.join(ACTIVE_FILE)) {
                fs::rename(&target, &prepared)?;
                if had_previous {
                    fs::rename(&previous, &target)?;
                }
                return Err(error.into());
            }
            File::open(&root)?.sync_all()?;
            if had_previous {
                let _ = fs::remove_dir_all(previous);
            }
            if let Some(old) = installed.filter(|old| old.version != package.version) {
                let _ = fs::remove_dir_all(root.join(old.version));
            }
            Ok(())
        })
        .await
        .map_err(|_| error(gettext("Image engine installation was interrupted.")))?
    }

    pub(crate) fn remove(&self, data: &Path) -> Result<()> {
        let root = engine_root(data);
        let _lock = lock(&root)?;
        clean_staging(&root);
        if Self::installed(data).is_none_or(|active| active.version != self.version) {
            return Err(error(gettext(
                "The installed image engine version has changed.",
            )));
        }
        let target = root.join(&self.version);
        let active_path = root.join(ACTIVE_FILE);
        let target_exists = fs::symlink_metadata(&target).is_ok();
        let staging = Staging::new(&root)?;
        let removed = staging.path.join("engine");
        if target_exists {
            fs::rename(&target, &removed)?;
        }
        if let Err(error) = fs::remove_file(active_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            if target_exists {
                fs::rename(removed, target)?;
            }
            return Err(error.into());
        }
        File::open(root)?.sync_all()?;
        Ok(())
    }

    async fn download(
        &self,
        path: &Path,
        operation: &Operation,
        progress: &impl Fn(EngineProgress),
    ) -> Result<()> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .referer(false)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() < 8
                    && matches!(
                        attempt.url().host_str(),
                        Some(
                            "github.com"
                                | "release-assets.githubusercontent.com"
                                | "objects.githubusercontent.com"
                        )
                    )
                {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()?;
        let request = client
            .get(&self.url)
            .header(reqwest::header::ACCEPT_ENCODING, "identity");
        let response = tokio::select! {
            response = request.send() => response?,
            _ = operation.cancelled() => return operation.check(),
        };
        if response.status() != reqwest::StatusCode::OK {
            return Err(error(gettext(
                "GitHub could not provide the image engine package.",
            )));
        }
        if response
            .content_length()
            .is_some_and(|length| length != self.bytes)
        {
            return Err(invalid_package());
        }

        let mut output = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .await?;
        let mut stream = response.bytes_stream();
        let mut downloaded = 0;
        let mut checksum = Sha256::new();
        progress(EngineProgress::Downloading(downloaded));
        loop {
            let chunk = tokio::select! {
                chunk = stream.next() => chunk,
                _ = operation.cancelled() => return operation.check(),
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk?;
            downloaded += chunk.len() as u64;
            if downloaded > self.bytes {
                return Err(invalid_package());
            }
            output.write_all(&chunk).await?;
            checksum.update(&chunk);
            progress(EngineProgress::Downloading(downloaded));
        }
        if downloaded != self.bytes || hex_digest(checksum.finalize().as_slice()) != self.sha256 {
            return Err(invalid_package());
        }
        output.flush().await?;
        output.sync_all().await?;
        operation.check()
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}

fn revision(tag: &str) -> Option<(u64, &str)> {
    let (build, commit) = tag.strip_prefix("master-")?.split_once('-')?;
    let build = build.parse::<u64>().ok()?;
    ((7..=40).contains(&commit.len()) && commit.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some((build, commit))
}

fn engine_root(data: &Path) -> PathBuf {
    data.join("image-engine")
}

fn lock(root: &Path) -> Result<File> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join(".lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(std::fs::TryLockError::WouldBlock) => Err(error(gettext(
            "An image engine installation is already in progress.",
        ))),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

pub(super) fn clean_interrupted(data: &Path) {
    let root = engine_root(data);
    if root.is_dir()
        && let Ok(_lock) = lock(&root)
    {
        clean_staging(&root);
    }
}

fn clean_staging(root: &Path) {
    if let Ok(entries) = root.read_dir() {
        for item in entries.flatten() {
            let name = item.file_name();
            if name
                .to_str()
                .and_then(|name| name.strip_prefix(".install-"))
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                && item.file_type().is_ok_and(|kind| kind.is_dir())
            {
                let staging = item.path();
                let previous = staging.join("previous");
                if previous.is_dir()
                    && let Ok(version) = fs::read_to_string(staging.join("previous-version"))
                    && revision(&version).is_some()
                {
                    let target = root.join(version);
                    if fs::symlink_metadata(&target).is_err()
                        && fs::rename(&previous, &target).is_err()
                    {
                        continue;
                    }
                }
                let _ = fs::remove_dir_all(staging);
            }
        }
    }
}

fn extract(
    path: &Path,
    target: &Path,
    installed_bytes: Option<u64>,
    operation: &Operation,
) -> Result<u64> {
    let mut package = ZipArchive::new(File::open(path)?).map_err(|_| invalid_package())?;
    if package.len() > MAX_PAYLOAD_FILES {
        return Err(invalid_package());
    }
    let limit = installed_bytes.unwrap_or(MAX_INSTALLED_BYTES);
    let mut written = 0;
    let mut buffer = vec![0_u8; 128 * 1024];
    for name in ENGINE_FILES {
        operation.check()?;
        let mut source = match package.by_name(name) {
            Ok(source) => source,
            Err(zip::result::ZipError::FileNotFound) if !REQUIRED_FILES.contains(name) => {
                continue;
            }
            Err(_) => return Err(invalid_package()),
        };
        let expected = source.size();
        if !source.is_file() || expected == 0 || expected > limit - written {
            return Err(invalid_package());
        }

        let file = target.join(name);
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)?;
        let mut size = 0;
        loop {
            operation.check()?;
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > expected {
                return Err(invalid_package());
            }
            output.write_all(&buffer[..count])?;
        }
        if size != expected {
            return Err(invalid_package());
        }
        if *name == "sd-cli" {
            output.set_permissions(fs::Permissions::from_mode(0o700))?;
        }
        output.sync_all()?;
        written += size;
    }
    if installed_bytes.is_some_and(|expected| written != expected) {
        return Err(invalid_package());
    }
    File::open(target)?.sync_all()?;
    Ok(written)
}

fn invalid_package() -> crate::error::MooseError {
    error(gettext("The image engine package failed verification."))
}

struct Staging {
    path: PathBuf,
}

impl Staging {
    fn new(root: &Path) -> Result<Self> {
        let path = root.join(format!(".install-{}", new_id()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self { path })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if fs::symlink_metadata(self.path.join("previous"))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
