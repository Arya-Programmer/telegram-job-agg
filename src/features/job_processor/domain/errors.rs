use crate::shared::domain::errors::DomainError;

#[derive(thiserror::Error, Debug)]
pub enum JobProcessorError {
    #[error("Invalid file name: {0}")]
    FileError(String),

    #[error("Invalid directory name: {0}")]
    DirectoryError(String),

    #[error("Invalid pattern syntax: {0}")]
    PatternError(String),

    #[error(transparent)]
    DomainError(#[from] DomainError),
}
