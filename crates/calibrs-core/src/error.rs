use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("migration error: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("xml error: {0}")]
    Xml(String),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("unsupported file: {}", .0.display())]
    Unsupported(PathBuf),
    #[error("invalid file {}: {reason}", path.display())]
    Invalid { path: PathBuf, reason: String },
    #[error("config error: {0}")]
    Config(String),
    #[error("not found")]
    NotFound,
}

impl From<roxmltree::Error> for Error {
    fn from(e: roxmltree::Error) -> Self {
        Error::Xml(e.to_string())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
