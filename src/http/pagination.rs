use super::extract::parse_query;
use crate::errors::AppError;
use axum::{extract::FromRequestParts, http::request::Parts};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const MAX_CURSOR_LENGTH: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pagination<const DEFAULT: u32 = 20, const MAX: u32 = 100> {
    page: u32,
    per_page: u32,
}

#[derive(Deserialize)]
struct PageQuery {
    page: Option<u32>,
    per_page: Option<u32>,
}

impl<const DEFAULT: u32, const MAX: u32> Pagination<DEFAULT, MAX> {
    pub fn new(page: Option<u32>, per_page: Option<u32>) -> Result<Self, AppError> {
        let page = page.unwrap_or(1);
        if page == 0 {
            return Err(AppError::field("page", "range", "page must be at least 1"));
        }
        Ok(Self {
            page,
            per_page: checked_per_page(per_page, DEFAULT, MAX)?,
        })
    }

    pub fn page(&self) -> u32 {
        self.page
    }

    pub fn per_page(&self) -> u32 {
        self.per_page
    }

    pub fn limit(&self) -> u64 {
        self.per_page.into()
    }

    pub fn offset(&self) -> u64 {
        u64::from(self.page - 1) * u64::from(self.per_page)
    }
}

impl<const DEFAULT: u32, const MAX: u32, S: Send + Sync> FromRequestParts<S>
    for Pagination<DEFAULT, MAX>
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppError> {
        let query: PageQuery = parse_query(parts)?;
        Self::new(query.page, query.per_page)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page<T> {
    pub data: Vec<T>,
    pub meta: PageMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PageMeta {
    pub page: u32,
    pub per_page: u32,
    pub total: u64,
    pub last_page: u64,
}

impl<T> Page<T> {
    pub fn new<const DEFAULT: u32, const MAX: u32>(
        data: Vec<T>,
        total: u64,
        pagination: Pagination<DEFAULT, MAX>,
    ) -> Self {
        Self {
            data,
            meta: PageMeta {
                page: pagination.page,
                per_page: pagination.per_page,
                total,
                last_page: total.div_ceil(pagination.limit()).max(1),
            },
        }
    }

    pub fn map<U>(self, f: impl FnMut(T) -> U) -> Page<U> {
        Page {
            data: self.data.into_iter().map(f).collect(),
            meta: self.meta,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorPagination<const DEFAULT: u32 = 20, const MAX: u32 = 100> {
    cursor: Option<String>,
    per_page: u32,
}

#[derive(Deserialize)]
struct CursorQuery {
    cursor: Option<String>,
    per_page: Option<u32>,
}

impl<const DEFAULT: u32, const MAX: u32> CursorPagination<DEFAULT, MAX> {
    pub fn new(cursor: Option<String>, per_page: Option<u32>) -> Result<Self, AppError> {
        Ok(Self {
            cursor: cursor.filter(|cursor| !cursor.is_empty()),
            per_page: checked_per_page(per_page, DEFAULT, MAX)?,
        })
    }

    pub fn per_page(&self) -> u32 {
        self.per_page
    }

    pub fn fetch_limit(&self) -> u64 {
        u64::from(self.per_page) + 1
    }

    pub fn after<K: DeserializeOwned>(&self) -> Result<Option<K>, AppError> {
        let Some(cursor) = &self.cursor else {
            return Ok(None);
        };
        Some(cursor)
            .filter(|cursor| cursor.len() <= MAX_CURSOR_LENGTH)
            .and_then(|cursor| URL_SAFE_NO_PAD.decode(cursor).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(Some)
            .ok_or_else(|| AppError::field("cursor", "invalid", "cursor is invalid"))
    }
}

impl<const DEFAULT: u32, const MAX: u32, S: Send + Sync> FromRequestParts<S>
    for CursorPagination<DEFAULT, MAX>
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppError> {
        let query: CursorQuery = parse_query(parts)?;
        Self::new(query.cursor, query.per_page)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CursorPage<T> {
    pub data: Vec<T>,
    pub next_cursor: Option<String>,
}

impl<T> CursorPage<T> {
    pub fn new<K: Serialize, const DEFAULT: u32, const MAX: u32>(
        mut rows: Vec<T>,
        pagination: &CursorPagination<DEFAULT, MAX>,
        key: impl FnOnce(&T) -> K,
    ) -> Result<Self, AppError> {
        let size = pagination.per_page as usize;
        let more = rows.len() > size;
        rows.truncate(size);
        let next_cursor = match rows.last() {
            Some(last) if more => Some(encode(&key(last))?),
            _ => None,
        };
        Ok(Self {
            data: rows,
            next_cursor,
        })
    }

    pub fn map<U>(self, f: impl FnMut(T) -> U) -> CursorPage<U> {
        CursorPage {
            data: self.data.into_iter().map(f).collect(),
            next_cursor: self.next_cursor,
        }
    }
}

fn encode<K: Serialize>(key: &K) -> Result<String, AppError> {
    let cursor = serde_json::to_vec(key)
        .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
        .map_err(|_| AppError::Internal("cursor serialization failed".into()))?;
    if cursor.len() > MAX_CURSOR_LENGTH {
        return Err(AppError::Internal("cursor too long".into()));
    }
    Ok(cursor)
}

fn checked_per_page(value: Option<u32>, default: u32, max: u32) -> Result<u32, AppError> {
    let value = value.unwrap_or(default);
    if value == 0 || value > max {
        return Err(AppError::field(
            "per_page",
            "range",
            format!("per_page must be between 1 and {max}"),
        ));
    }
    Ok(value)
}
