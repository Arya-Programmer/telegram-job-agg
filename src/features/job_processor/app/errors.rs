use crate::{
    app::errors::GlobalAppError, features::job_processor::domain::errors::JobProcessorError,
    shared::domain::errors::DomainError,
};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum RepositoryError {
    #[error("Database error: {0}")]
    DatabaseError(String),
    #[error("Invalid ID: {0}")]
    InvalidId(String),
    #[error("Document decoding error: {0}")]
    Decode(String),
    #[error("Entity not found")]
    NotFound,
}

#[derive(Error, Debug)]
pub enum IntegrationError {
    #[error("Upstream temporarily unavailable")]
    TemporarilyUnavailable,

    #[error("Upstream rejected the request")]
    Rejected,

    #[error("Upstream request failed: {0}")]
    RequestFailed(String),

    #[error("Publish failed: {0}")]
    PublishFailed(String),
}

#[derive(Error, Debug)]
pub enum AppError {
    #[error(transparent)]
    JobProcessorError(#[from] JobProcessorError),

    // #[error(transparent)]
    // RepositoryError(#[from] RepositoryError),
    #[error(transparent)]
    IntegrationError(#[from] IntegrationError),

    #[error(transparent)]
    Domain(#[from] DomainError),

    #[error(transparent)]
    Global(#[from] GlobalAppError),
}
