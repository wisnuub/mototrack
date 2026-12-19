use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use moto_shared::api::ApiError;

/// Anything a handler can fail with. `Client` text is shown to the user as is.
#[derive(Debug)]
pub enum Error {
    Client(StatusCode, String),
    Internal(anyhow::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn bad(msg: impl Into<String>) -> Error {
    Error::Client(StatusCode::BAD_REQUEST, msg.into())
}
pub fn not_found() -> Error {
    Error::Client(StatusCode::NOT_FOUND, "Tidak ditemukan".into())
}
pub fn forbidden() -> Error {
    Error::Client(StatusCode::FORBIDDEN, "Kamu tidak punya akses".into())
}
pub fn unauthorized(msg: &str) -> Error {
    Error::Client(StatusCode::UNAUTHORIZED, msg.into())
}

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Self::Internal(e.into())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (code, error) = match self {
            Self::Client(c, m) => (c, m),
            Self::Internal(e) => {
                tracing::error!("{e:#}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Server bermasalah, coba lagi".into(),
                )
            }
        };
        (code, Json(ApiError { error })).into_response()
    }
}

/// True when an insert hit a unique index.
pub fn is_duplicate(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .is_some_and(|d| d.is_unique_violation())
}
