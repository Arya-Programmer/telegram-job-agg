#[derive(thiserror::Error, Debug)]
pub enum DomainError {
    #[error("Invalid value: {0}")]
    InvalidValue(String),

    #[error("Empty value: {0}")]
    EmptyValue(String),
}
