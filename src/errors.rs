use serde::Serialize;
use std::{borrow::Cow, collections::BTreeMap, fmt};

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AppError {
    Configuration(String),
    Unavailable(String),
    PayloadTooLarge,
    RequestTimeout,
    UnsupportedMediaType,
    Conflict(String),
    Forbidden(String),
    Internal(String),
    NotFound(String),
    Persistence(String),
    TooManyRequests(String),
    Unauthorized(String),
    Validation(String),
    Fields(FieldErrors),
    Coded {
        kind: CodedKind,
        code: &'static str,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodedKind {
    Conflict,
    Forbidden,
    NotFound,
    Validation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldError {
    pub code: Cow<'static, str>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct FieldErrors(BTreeMap<String, Vec<FieldError>>);

impl FieldErrors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(
        &mut self,
        field: impl Into<String>,
        code: impl Into<Cow<'static, str>>,
        message: impl Into<String>,
    ) {
        self.0.entry(field.into()).or_default().push(FieldError {
            code: code.into(),
            message: message.into(),
        });
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, field: &str) -> &[FieldError] {
        self.0.get(field).map_or(&[], Vec::as_slice)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[FieldError])> {
        self.0
            .iter()
            .map(|(field, errors)| (field.as_str(), errors.as_slice()))
    }

    pub fn into_result(self) -> Result<(), AppError> {
        if self.is_empty() {
            return Ok(());
        }
        Err(AppError::Fields(self))
    }
}

impl fmt::Display for FieldErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut errors = self.0.values().flatten();
        let Some(first) = errors.next() else {
            return f.write_str("invalid request");
        };
        f.write_str(&first.message)?;
        match errors.count() {
            0 => Ok(()),
            1 => f.write_str(" (and 1 more error)"),
            more => write!(f, " (and {more} more errors)"),
        }
    }
}

impl AppError {
    pub fn conflict_code(code: &'static str, message: impl Into<String>) -> Self {
        Self::coded(CodedKind::Conflict, code, message)
    }

    pub fn forbidden_code(code: &'static str, message: impl Into<String>) -> Self {
        Self::coded(CodedKind::Forbidden, code, message)
    }

    pub fn not_found_code(code: &'static str, message: impl Into<String>) -> Self {
        Self::coded(CodedKind::NotFound, code, message)
    }

    pub fn validation_code(code: &'static str, message: impl Into<String>) -> Self {
        Self::coded(CodedKind::Validation, code, message)
    }

    fn coded(kind: CodedKind, code: &'static str, message: impl Into<String>) -> Self {
        Self::Coded {
            kind,
            code,
            message: message.into(),
        }
    }

    pub fn field(
        field: impl Into<String>,
        code: impl Into<Cow<'static, str>>,
        message: impl Into<String>,
    ) -> Self {
        let mut errors = FieldErrors::new();
        errors.add(field, code, message);
        Self::Fields(errors)
    }

    pub fn on_field(self, field: impl Into<String>, code: impl Into<Cow<'static, str>>) -> Self {
        match self {
            Self::Validation(message) => Self::field(field, code, message),
            other => other,
        }
    }

    pub fn client_message(&self) -> Cow<'_, str> {
        match self {
            Self::PayloadTooLarge => "request body too large".into(),
            Self::RequestTimeout => "request timed out".into(),
            Self::UnsupportedMediaType => "application/json required".into(),
            Self::Persistence(_) | Self::Internal(_) => "internal server error".into(),
            Self::Configuration(_) | Self::Unavailable(_) => "service unavailable".into(),
            Self::Fields(errors) => errors.to_string().into(),
            Self::Conflict(message)
            | Self::Forbidden(message)
            | Self::NotFound(message)
            | Self::TooManyRequests(message)
            | Self::Unauthorized(message)
            | Self::Validation(message)
            | Self::Coded { message, .. } => message.into(),
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge => write!(f, "request body too large"),
            Self::RequestTimeout => write!(f, "request timed out"),
            Self::UnsupportedMediaType => write!(f, "unsupported media type"),
            Self::Unavailable(_) => write!(f, "service unavailable"),
            Self::Configuration(message) => write!(f, "configuration error: {message}"),
            Self::Conflict(message) => write!(f, "conflict: {message}"),
            Self::Forbidden(message) => write!(f, "forbidden: {message}"),
            Self::Internal(message) => write!(f, "internal error: {message}"),
            Self::NotFound(message) => write!(f, "not found: {message}"),
            Self::Persistence(message) => write!(f, "persistence error: {message}"),
            Self::TooManyRequests(message) => write!(f, "too many requests: {message}"),
            Self::Unauthorized(message) => write!(f, "unauthorized: {message}"),
            Self::Validation(message) => write!(f, "validation error: {message}"),
            Self::Fields(errors) => write!(f, "validation error: {errors}"),
            Self::Coded { code, message, .. } => write!(f, "{code}: {message}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<FieldErrors> for AppError {
    fn from(errors: FieldErrors) -> Self {
        Self::Fields(errors)
    }
}

#[cfg(feature = "sqlx")]
fn connection_lost(error: &sqlx::Error) -> bool {
    matches!(
        error,
        sqlx::Error::PoolTimedOut
            | sqlx::Error::PoolClosed
            | sqlx::Error::Io(_)
            | sqlx::Error::Tls(_)
    )
}

#[cfg(feature = "sqlx")]
fn database_error(error: Option<&sqlx::Error>, unavailable: bool) -> AppError {
    tracing::error!(
        event = "database.error",
        code = ?error.and_then(|e| e.as_database_error()).and_then(|e| e.code())
    );
    if unavailable {
        AppError::Unavailable("database unavailable".into())
    } else {
        AppError::Persistence("database operation failed".into())
    }
}

#[cfg(feature = "sqlx")]
impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        database_error(Some(&error), connection_lost(&error))
    }
}

#[cfg(feature = "sea-orm")]
impl From<sea_orm::DbErr> for AppError {
    fn from(error: sea_orm::DbErr) -> Self {
        use sea_orm::{DbErr, RuntimeErr};
        let source = match &error {
            DbErr::Conn(RuntimeErr::SqlxError(error))
            | DbErr::Exec(RuntimeErr::SqlxError(error))
            | DbErr::Query(RuntimeErr::SqlxError(error)) => Some(error.as_ref()),
            _ => None,
        };
        let unavailable = matches!(error, DbErr::ConnectionAcquire(_) | DbErr::Conn(_))
            || source.is_some_and(connection_lost);
        database_error(source, unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_errors_summarize_the_first_message() {
        let mut errors = FieldErrors::new();
        assert!(errors.clone().into_result().is_ok());
        errors.add("email", "email", "email is invalid");
        assert_eq!(errors.to_string(), "email is invalid");
        errors.add("name", "required", "name is required");
        assert_eq!(errors.to_string(), "email is invalid (and 1 more error)");
        errors.add("name", "length", "name is short");
        assert_eq!(errors.to_string(), "email is invalid (and 2 more errors)");
        assert_eq!(errors.get("name").len(), 2);
        assert!(errors.get("other").is_empty());
        assert!(errors.into_result().is_err());
    }

    #[test]
    fn on_field_only_moves_validation_errors() {
        let moved = AppError::Validation("too common".into()).on_field("password", "password");
        assert_eq!(moved, AppError::field("password", "password", "too common"));
        let kept = AppError::NotFound("gone".into());
        assert_eq!(kept.clone().on_field("password", "password"), kept);
    }

    #[test]
    fn internal_details_never_reach_the_client() {
        for error in [
            AppError::Internal("secret".into()),
            AppError::Persistence("secret".into()),
            AppError::Configuration("secret".into()),
            AppError::Unavailable("secret".into()),
        ] {
            assert!(!error.client_message().contains("secret"));
        }
    }

    #[cfg(feature = "sqlx")]
    #[test]
    fn lost_connections_are_unavailable() {
        assert!(matches!(
            AppError::from(sqlx::Error::PoolTimedOut),
            AppError::Unavailable(_)
        ));
        assert!(matches!(
            AppError::from(sqlx::Error::RowNotFound),
            AppError::Persistence(_)
        ));
    }

    #[cfg(feature = "sea-orm")]
    #[test]
    fn sea_orm_errors_follow_the_same_rules() {
        use sea_orm::{DbErr, RuntimeErr};
        let lost = DbErr::Query(RuntimeErr::SqlxError(sqlx::Error::PoolClosed.into()));
        assert!(matches!(AppError::from(lost), AppError::Unavailable(_)));
        let failed = DbErr::Custom("boom".into());
        assert!(matches!(AppError::from(failed), AppError::Persistence(_)));
    }
}
