use thiserror::Error;

pub type Result<T> = std::result::Result<T, FritzError>;

#[derive(Debug, Error)]
pub enum FritzError {
    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("Network error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("XML processing error: {0}")]
    Xml(String),

    #[error("Authentication failed: {0}")]
    AuthFailed(String),

    #[error("Sign-in temporarily blocked (wait {0} seconds)")]
    LoginBlocked(u64),

    #[error("HTTP error {status}: {body}")]
    HttpStatus { status: u16, body: String },

    #[error("SOAP error ({code}): {description}")]
    SoapFault { code: String, description: String },
}
