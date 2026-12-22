use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KiteError {
    #[error("the Kite login has ended; run `stockstar login`")]
    SessionEnded,
    #[error("Kite refused the request: {message} ({kind})")]
    Refused { kind: String, message: String },
    #[error("Kite is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("cannot reach Kite: {0}")]
    Network(String),
    #[error("Kite sent a response that does not make sense: {0}")]
    BadResponse(String),
}

impl KiteError {
    /// Drops the address from the message, because some requests carry the
    /// access token in it.
    pub(super) fn network(error: reqwest::Error) -> Self {
        let error = error.without_url();
        let mut text = error.to_string();
        let mut cause = std::error::Error::source(&error);
        while let Some(inner) = cause {
            text = format!("{text}: {inner}");
            cause = inner.source();
        }
        Self::Network(text)
    }

    /// Whether the same request may work a moment later.
    pub(super) fn is_passing(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::Network(_))
    }
}
