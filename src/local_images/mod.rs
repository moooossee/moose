mod catalog;
mod engine;
mod install;
mod models;
mod upscaler;

use std::{
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    error::Result,
    i18n::{gettext, gettext_noop},
};

pub(crate) use catalog::{ImageProfile, MODEL_GROUPS, Recipe, recipe_for};
pub(crate) use engine::Engine;
pub(crate) use install::{EnginePackage, EngineProgress};
pub(crate) use models::Catalog;
pub(crate) use upscaler::Upscaler;

pub(crate) const MAX_PROMPT_CHARS: usize = 4000;

#[derive(Clone)]
pub(crate) struct Operation(watch::Sender<bool>);

impl Default for Operation {
    fn default() -> Self {
        Self(watch::channel(false).0)
    }
}

impl Operation {
    pub(crate) fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(error(gettext("Operation cancelled.")));
        }
        Ok(())
    }

    async fn cancelled(&self) {
        let mut receiver = self.0.subscribe();
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) enum Component {
    Checkpoint,
    Diffusion,
    Vae,
    ClipL,
    ClipG,
    T5,
    Encoder,
    VisionEncoder,
}

impl Component {
    pub(crate) const fn flag(self) -> &'static str {
        match self {
            Self::Checkpoint => "--model",
            Self::Diffusion => "--diffusion-model",
            Self::Vae => "--vae",
            Self::ClipL => "--clip_l",
            Self::ClipG => "--clip_g",
            Self::T5 => "--t5xxl",
            Self::Encoder => "--llm",
            Self::VisionEncoder => "--llm_vision",
        }
    }

    pub(crate) fn label(self) -> String {
        gettext(match self {
            Self::Checkpoint => gettext_noop("Checkpoint"),
            Self::Diffusion => gettext_noop("Diffusion Model"),
            Self::Vae => gettext_noop("VAE"),
            Self::ClipL => gettext_noop("CLIP-L"),
            Self::ClipG => gettext_noop("CLIP-G"),
            Self::T5 => gettext_noop("T5-XXL"),
            Self::Encoder => gettext_noop("Text Encoder"),
            Self::VisionEncoder => gettext_noop("Vision Encoder"),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) enum EditMode {
    #[default]
    None,
    Reference,
    ImageToImage,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Model {
    pub id: String,
    pub name: String,
    pub can_generate: bool,
    pub edit: EditMode,
    pub files: Vec<ModelFile>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ModelFile {
    pub component: Component,
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Options {
    pub width: u32,
    pub height: u32,
    pub steps: Option<u32>,
    pub guidance: Option<f32>,
    pub seed: Option<u32>,
    pub cpu: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            width: 768,
            height: 768,
            steps: None,
            guidance: None,
            seed: None,
            cpu: false,
        }
    }
}

impl Options {
    pub(crate) fn validate(&self) -> Result<()> {
        if [self.width, self.height]
            .iter()
            .any(|size| !(256..=2048).contains(size) || size % 64 != 0)
            || self.steps.is_some_and(|steps| !(1..=100).contains(&steps))
            || self
                .guidance
                .is_some_and(|value| !(0.0..=30.0).contains(&value))
        {
            return Err(error(gettext("Check the image generation settings.")));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Sampling {
    pub method: &'static str,
    pub scheduler: Option<&'static str>,
    pub sigmas: Option<SigmaSchedule>,
}

#[derive(Clone, Copy)]
pub(crate) struct SigmaSchedule {
    pub preset: &'static str,
    pub steps: u32,
}

impl Sampling {
    pub const fn new(method: &'static str) -> Self {
        Self {
            method,
            scheduler: None,
            sigmas: None,
        }
    }
}

pub(crate) struct Request {
    pub prompt: String,
    pub options: Options,
    pub source: Option<Vec<u8>>,
    pub files: Vec<(Component, PathBuf)>,
    pub edit: EditMode,
    pub sampling: Option<Sampling>,
}

pub(crate) fn error(message: impl Into<String>) -> crate::error::MooseError {
    crate::attachments::error(message)
}

pub(crate) fn clean_interrupted(data: &Path, cache: &Path) {
    install::clean_interrupted(data);
    for (directory, prefixes) in [
        (data.join("image-models"), &[".install-", ".remove-"][..]),
        (cache.join("image-work"), &[".work-"][..]),
        (upscaler::directory(data), &[".work-"][..]),
    ] {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let interrupted = name.to_str().is_some_and(|name| {
                prefixes.iter().any(|prefix| {
                    name.strip_prefix(*prefix)
                        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                })
            });
            if interrupted && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

fn check_disk_space(path: &Path, bytes: u64) -> Result<()> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| error(gettext("The image storage location is invalid.")))?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let info = unsafe { info.assume_init() };
    if u128::from(info.f_bavail) * u128::from(info.f_frsize) < u128::from(bytes) + 16 * 1024 * 1024
    {
        return Err(error(gettext(
            "There is not enough free disk space for this installation.",
        )));
    }
    Ok(())
}
