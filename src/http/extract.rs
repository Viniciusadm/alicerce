use crate::{
    errors::AppError,
    validation::{join, validate},
};
use axum::{
    body::Bytes,
    extract::{FromRequest, FromRequestParts, Request},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE, request::Parts},
    response::IntoResponse,
};
use serde::de::DeserializeOwned;
use serde_path_to_error::{Path, Segment};
use validator::Validate;

const MAX_FIELD_LENGTH: usize = 64;

#[derive(Debug, Clone)]
pub struct ApiJson<T>(pub T);

#[derive(Debug, Clone)]
pub struct ValidJson<T>(pub T);

#[derive(Debug, Clone)]
pub struct ApiQuery<T>(pub T);

#[derive(Debug, Clone)]
pub struct ValidQuery<T>(pub T);

impl<T, S> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppError> {
        if !is_json(request.headers()) {
            return Err(AppError::UnsupportedMediaType);
        }
        let body = Bytes::from_request(request, state).await.map_err(|error| {
            match error.into_response().status() {
                StatusCode::PAYLOAD_TOO_LARGE => AppError::PayloadTooLarge,
                _ => AppError::Validation("invalid request body".into()),
            }
        })?;
        parse_json(&body).map(Self)
    }
}

impl<T, S> FromRequest<S> for ValidJson<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppError> {
        let ApiJson(value) = ApiJson::<T>::from_request(request, state).await?;
        validate(&value)?;
        Ok(Self(value))
    }
}

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppError> {
        parse_query(parts).map(Self)
    }
}

impl<T, S> FromRequestParts<S> for ValidQuery<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppError> {
        let value = parse_query(parts)?;
        validate(&value)?;
        Ok(Self(value))
    }
}

fn is_json(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let essence = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    essence == "application/json"
        || (essence.starts_with("application/") && essence.ends_with("+json"))
}

fn parse_json<T: DeserializeOwned>(body: &[u8]) -> Result<T, AppError> {
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    let value = serde_path_to_error::deserialize(&mut deserializer).map_err(|error| {
        if error.inner().is_data() {
            field_error(error.path(), &error.inner().to_string(), "body")
        } else {
            invalid_json()
        }
    })?;
    deserializer.end().map_err(|_| invalid_json())?;
    Ok(value)
}

pub(super) fn parse_query<T: DeserializeOwned>(parts: &Parts) -> Result<T, AppError> {
    let query = parts.uri.query().unwrap_or_default();
    let deserializer =
        serde_urlencoded::Deserializer::new(form_urlencoded::parse(query.as_bytes()));
    serde_path_to_error::deserialize(deserializer)
        .map_err(|error| field_error(error.path(), &error.inner().to_string(), "query"))
}

fn invalid_json() -> AppError {
    AppError::Validation("invalid JSON".into())
}

fn field_error(path: &Path, detail: &str, source: &str) -> AppError {
    let path = dotted(path);
    let named = |marker: &str| {
        let name = detail.strip_prefix(marker)?.split('`').next()?;
        Some(name.chars().take(MAX_FIELD_LENGTH).collect::<String>())
    };
    let locate = |name: &str| {
        if path == name || path.ends_with(&format!(".{name}")) {
            path.clone()
        } else {
            join(&path, name)
        }
    };
    if let Some(name) = named("missing field `") {
        let field = join(&path, &name);
        let message = format!("{field} is required");
        return AppError::field(field, "required", message);
    }
    if let Some(name) = named("unknown field `") {
        let field = locate(&name);
        let message = format!("{field} is not allowed");
        return AppError::field(field, "unknown", message);
    }
    if let Some(name) = named("duplicate field `") {
        let field = locate(&name);
        let message = format!("{field} is duplicated");
        return AppError::field(field, "duplicate", message);
    }
    if path.is_empty() {
        return AppError::Validation(format!("invalid request {source}"));
    }
    let message = format!("{path} is invalid");
    AppError::field(path, "invalid", message)
}

fn dotted(path: &Path) -> String {
    path.iter().fold(String::new(), |prefix, segment| {
        let name = match segment {
            Segment::Seq { index } => index.to_string(),
            Segment::Map { key } => key.chars().take(MAX_FIELD_LENGTH).collect(),
            Segment::Enum { variant } => variant.clone(),
            Segment::Unknown => return prefix,
        };
        join(&prefix, &name)
    })
}
