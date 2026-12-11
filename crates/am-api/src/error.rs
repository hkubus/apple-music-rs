use thiserror::Error;

/// Errors produced by the Apple Music API client.
#[derive(Debug, Error)]
pub enum ApiError {
    #[error("authentication error: {0}")]
    Auth(String),

    #[error("unauthorized (HTTP 401): developer or music user token rejected")]
    Unauthorized,

    #[error("rate limited (HTTP 429) after retries")]
    RateLimited,

    #[error("Apple Music API error (HTTP {status}): {message}")]
    ApiResponse { status: u16, message: String },

    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),

    #[error("JSON serialization/deserialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TTML lyrics parse error: {0}")]
    TtmlParse(String),
}

pub type Result<T> = std::result::Result<T, ApiError>;
