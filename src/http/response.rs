use crate::errors::{AppError, CodedKind, FieldErrors};
use axum::{
    Json,
    http::{HeaderValue, StatusCode, header::RETRY_AFTER},
    response::{IntoResponse, Response},
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct ErrorResponse {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<FieldErrors>,
}

impl AppError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Unavailable(_) | Self::Configuration(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::RequestTimeout => StatusCode::REQUEST_TIMEOUT,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Validation(_) | Self::Fields(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Persistence(_) | Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Coded { kind, .. } => match kind {
                CodedKind::Conflict => StatusCode::CONFLICT,
                CodedKind::Forbidden => StatusCode::FORBIDDEN,
                CodedKind::NotFound => StatusCode::NOT_FOUND,
                CodedKind::Validation => StatusCode::UNPROCESSABLE_ENTITY,
            },
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => "unavailable",
            Self::RequestTimeout => "request_timeout",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::Configuration(_) => "configuration_error",
            Self::Conflict(_) => "conflict",
            Self::Forbidden(_) => "forbidden",
            Self::NotFound(_) => "not_found",
            Self::TooManyRequests(_) => "too_many_requests",
            Self::Unauthorized(_) => "unauthorized",
            Self::Validation(_) | Self::Fields(_) => "validation_error",
            Self::Persistence(_) | Self::Internal(_) => "internal_error",
            Self::Coded { code, .. } => code,
        }
    }

    fn log(&self) {
        match self {
            Self::Forbidden(_) => tracing::warn!(event = "authorization.denied"),
            Self::Unauthorized(_) => tracing::info!(event = "authentication.denied"),
            Self::TooManyRequests(_) => tracing::warn!(event = "request.rate_limited"),
            Self::Unavailable(_) => tracing::warn!(event = "service.unavailable"),
            Self::Persistence(_) | Self::Internal(_) => {
                tracing::error!(error = %self, "request failed with an internal error");
            }
            _ => {}
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        self.log();
        let retry = matches!(self, Self::TooManyRequests(_) | Self::Unavailable(_));
        let status = self.status();
        let code = self.code().to_owned();
        let message = self.client_message().into_owned();
        let errors = match self {
            Self::Fields(errors) => Some(errors),
            _ => None,
        };
        let body = ErrorResponse {
            code,
            message,
            errors,
        };
        let mut response = (status, Json(body)).into_response();
        if retry {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("60"));
        }
        response
    }
}
