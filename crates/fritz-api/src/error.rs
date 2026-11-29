use thiserror::Error;

pub type Result<T> = std::result::Result<T, FritzError>;

#[derive(Debug, Error)]
pub enum FritzError {
    #[error("Ungültige Konfiguration: {0}")]
    InvalidConfig(String),

    #[error("Netzwerkfehler: {0}")]
    Http(#[from] reqwest::Error),

    #[error("XML-Verarbeitungsfehler: {0}")]
    Xml(String),

    #[error("Authentifizierung fehlgeschlagen: {0}")]
    AuthFailed(String),

    #[error("Login vorübergehend gesperrt (Wartezeit: {0} Sekunden)")]
    LoginBlocked(u64),

    #[error("HTTP-Fehler {status}: {body}")]
    HttpStatus { status: u16, body: String },

    #[error("SOAP-Fehler ({code}): {description}")]
    SoapFault { code: String, description: String },
}
