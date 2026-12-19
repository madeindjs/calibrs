//! Core of calibrs: library database, scanning, metadata extraction.

pub mod error;
pub mod metadata;
pub mod model;

pub use error::{Error, Result};
pub mod db;

pub use db::Db;
mod comic_epub;
pub mod config;
pub mod device;
pub mod edit;
pub mod import;
pub mod kobo;
pub mod launcher;
pub mod organize;
pub mod pages;
pub mod scan;
pub mod series;
mod sync;
pub mod thumbs;
