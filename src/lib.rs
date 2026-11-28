pub mod attachments;
pub mod chat;
pub mod conversations;
pub mod core;
pub mod documents;
pub mod error;
pub mod logging;
pub mod models;
pub mod ollama;
pub mod platform;
pub mod profiles;
pub mod providers;
pub mod runtime;
pub mod storage;
pub mod tools;

pub(crate) mod i18n;

#[cfg(feature = "gui")]
pub(crate) mod local_images;

#[cfg(feature = "gui")]
pub mod ui;

pub const APPLICATION_ID: &str = "io.github.moooossee.Moose";
pub const APPLICATION_NAME: &str = "Moose";
