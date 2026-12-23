use thiserror::Error;

use crate::http::HttpError;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UpstoxError {
    #[error(
        "Upstox knows no share with this ISIN on this exchange; a share gets a new ISIN after a \
         split"
    )]
    UnknownShare,
    #[error(
        "Upstox does not accept the token; it may be incomplete or older than a year. Make a new \
         one under Analytics on account.upstox.com/developer/apps"
    )]
    BadToken,
    #[error("no Upstox token is stored")]
    NoToken,
    #[error("Upstox refused the request: {message} ({code})")]
    Refused { code: String, message: String },
    #[error("Upstox is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("cannot reach Upstox: {0}")]
    Network(String),
    #[error("Upstox sent a response that does not make sense: {0}")]
    BadResponse(String),
}

impl From<HttpError> for UpstoxError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::Unavailable(status) => Self::Unavailable(status),
            HttpError::Network(reason) => Self::Network(reason),
            HttpError::TooLarge => Self::BadResponse("it is too large".to_owned()),
        }
    }
}
