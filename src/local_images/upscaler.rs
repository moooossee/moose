use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::Result;

use super::{
    Operation, check_disk_space,
    engine::Work,
    models::{download_file, http_client},
};

pub(crate) struct Upscaler;

impl Upscaler {
    pub(crate) const NAME: &str = "Real-ESRGAN ×4";
    pub(crate) const SIZE: u64 = 67_040_989;
    pub(crate) const MODEL_CARD: &str = "https://github.com/xinntao/Real-ESRGAN";
    const URL: &str =
        "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.1.0/RealESRGAN_x4plus.pth";
    const SHA256: &str = "4fa0d38905f75ac06eb49a7951b426670021be3018265fd191d2125df9d682f1";

    pub(crate) fn installed(data: &Path) -> Option<PathBuf> {
        let path = Self::path(data);
        fs::metadata(&path)
            .is_ok_and(|file| file.is_file() && file.len() == Self::SIZE)
            .then_some(path)
    }

    pub(crate) async fn install(
        data: &Path,
        operation: &Operation,
        progress: impl Fn(u64),
    ) -> Result<PathBuf> {
        operation.check()?;
        if let Some(path) = Self::installed(data) {
            return Ok(path);
        }
        let work = Work::new(&directory(data))?;
        check_disk_space(&work.0, Self::SIZE)?;
        let stage = work.0.join("weights.pth");
        let client = http_client(|host| {
            matches!(
                host,
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        })?;
        download_file(
            &client,
            &stage,
            Self::URL,
            Self::SIZE,
            Self::SHA256,
            operation,
            progress,
        )
        .await?;
        operation.check()?;
        let path = Self::path(data);
        tokio::fs::rename(stage, &path).await?;
        Ok(path)
    }

    pub(crate) fn remove(data: &Path) -> Result<()> {
        Ok(fs::remove_file(Self::path(data))?)
    }

    fn path(data: &Path) -> PathBuf {
        directory(data).join("RealESRGAN_x4plus.pth")
    }
}

pub(super) fn directory(data: &Path) -> PathBuf {
    data.join("image-upscaler")
}
