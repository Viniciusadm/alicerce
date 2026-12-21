# alicerce

Shared building blocks for axum backends. A project depends on a tagged version instead of copying the code, so a fix is made once and each project upgrades when it wants to.

| Feature | What it adds |
| --- | --- |
| none | `errors`: `AppError`, `CodedKind`, `FieldErrors` |
| `validation` | `validation::validate` and conversion from [`validator`](https://docs.rs/validator) errors, re-exported as `alicerce::validator` |
| `http` | `http`: the axum 0.8 response for `AppError`, JSON and query extractors, pagination. Includes `validation` |
| `sqlx` | `From<sqlx::Error> for AppError` (sqlx 0.9) |
| `sea-orm` | `From<sea_orm::DbErr> for AppError` (SeaORM 2). Includes `sqlx` |

Requires Rust 1.94+.

## Errors

```json
{
  "code": "validation_error",
  "message": "email must be a valid email address (and 1 more error)",
  "errors": {
    "email": [{ "code": "email", "message": "email must be a valid email address" }],
    "password": [{ "code": "length", "message": "password must have a length between 15 and 128" }]
  }
}
```

`errors` is present only when the failure belongs to specific fields. `code` is stable, so a frontend can translate it. Internal, persistence, configuration and unavailable errors never send their details to the client.

`AppError::field("email", "taken", "email is already in use")` builds the same format from a use case, and `error.on_field("new_password", "password")` moves an `AppError::Validation` to a field.

`AppError` is `#[non_exhaustive]`: a `match` outside this crate needs a `_` arm.

## Validation

```rust
use alicerce::{errors::AppError, http::ValidJson, validator::Validate};

#[derive(serde::Deserialize, Validate)]
#[serde(deny_unknown_fields)]
struct CreateProduct {
    #[validate(length(min = 1, max = 140))]
    name: String,
    #[validate(range(min = 0))]
    price_cents: i64,
}

async fn create(ValidJson(body): ValidJson<CreateProduct>) -> Result<(), AppError> {
    Ok(())
}
```

The derive macro refers to the `validator` crate by name, so the project also needs `validator = { version = "0.21", features = ["derive"] }`.

| Extractor | Reads | Runs the rules |
| --- | --- | --- |
| `ApiJson<T>` | JSON body | no |
| `ValidJson<T>` | JSON body | yes |
| `ApiQuery<T>` | Query string | no |
| `ValidQuery<T>` | Query string | yes |

Broken rules are reported together. A body with the wrong shape (missing, unknown, duplicate or mistyped field) stops at the first problem, because serde does.

Rule errors use the Rust field name, not the one from `#[serde(rename)]` or `rename_all`; this is how `validator` works.

## Pagination

`Pagination` reads `page` and `per_page` (default 20, maximum 100). `Pagination<50, 500>` changes both limits for one route.

```rust
async fn list(pagination: Pagination) -> Result<Json<Page<Product>>, AppError> {
    let rows = repository.list(pagination.limit(), pagination.offset()).await?;
    let total = repository.count().await?;
    Ok(Json(Page::new(rows, total, pagination)))
}
```

```json
{ "data": [], "meta": { "page": 1, "per_page": 20, "total": 0, "last_page": 1 } }
```

`CursorPagination` reads `cursor` and `per_page`, for large or fast-growing lists. Fetch `fetch_limit()` rows, one more than the page, ordered by a unique key:

```rust
async fn feed(pagination: CursorPagination) -> Result<Json<CursorPage<Post>>, AppError> {
    let after: Option<i64> = pagination.after()?;
    let rows = repository.after(after, pagination.fetch_limit()).await?;
    Ok(Json(CursorPage::new(rows, &pagination, |post| post.id)?))
}
```

The cursor is encoded, not signed. A client can forge one, so never use it to decide what the client may see.

To combine pagination with filters, add another extractor: `pagination: Pagination, ValidQuery(filters): ValidQuery<Filters>`. `Filters` must not use `deny_unknown_fields`, since it also receives `page` and `per_page`.

## Versions

Before 1.0, a breaking change raises the minor version (`0.1` to `0.2`) and anything else raises the patch. Never move a published tag.

## Checks

```bash
cargo fmt --check
cargo clippy --all-features --all-targets -- -D warnings
cargo test --all-features
```
