use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UpstoxError {
    #[error(
        "Upstox knows no NSE share with this ISIN; a share gets a new ISIN after a split, \
         and one that trades only on BSE is not covered"
    )]
    UnknownShare,
    #[error("Upstox refused the request: {message} ({code})")]
    Refused { code: String, message: String },
    #[error("Upstox is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("cannot reach Upstox: {0}")]
    Network(String),
    #[error("Upstox sent a response that does not make sense: {0}")]
    BadResponse(String),
}

impl UpstoxError {
    pub(super) fn network(error: reqwest::Error) -> Self {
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
