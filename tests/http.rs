use alicerce::{
    errors::AppError,
    http::{
        ApiJson, ApiQuery, CursorPage, CursorPagination, Page, Pagination, ValidJson, ValidQuery,
    },
    validator::Validate,
};
use axum::{
    Json, Router,
    body::Body,
    extract::DefaultBodyLimit,
    http::{Request, StatusCode, header::CONTENT_TYPE},
    routing::{get, post},
};
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt;

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
struct Address {
    #[validate(length(min = 2))]
    city: String,
}

#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
struct Signup {
    #[validate(email)]
    email: String,
    #[validate(length(min = 1, max = 5))]
    display_name: String,
    #[serde(default)]
    #[validate(nested)]
    addresses: Vec<Address>,
}

#[derive(Deserialize, Validate)]
struct Filters {
    #[validate(length(min = 3))]
    search: String,
}

async fn valid_json(ValidJson(body): ValidJson<Signup>) -> String {
    format!(
        "{}|{}|{}",
        body.email,
        body.display_name,
        body.addresses.len()
    )
}

async fn api_json(ApiJson(body): ApiJson<Value>) -> Json<Value> {
    Json(body)
}

async fn api_query(ApiQuery(filters): ApiQuery<Filters>) -> String {
    filters.search
}

async fn valid_query(ValidQuery(filters): ValidQuery<Filters>) -> String {
    filters.search
}

async fn numbers(pagination: Pagination) -> Json<Page<String>> {
    let total = 45;
    let rows = (0..total)
        .skip(pagination.offset() as usize)
        .take(pagination.limit() as usize)
        .collect::<Vec<u64>>();
    Json(Page::new(rows, total, pagination).map(|n| n.to_string()))
}

async fn large(pagination: Pagination<50, 500>) -> String {
    format!("{}:{}", pagination.limit(), pagination.offset())
}

async fn feed(pagination: CursorPagination<2, 10>) -> Result<Json<CursorPage<u64>>, AppError> {
    let after: Option<u64> = pagination.after()?;
    let rows = (1..=5)
        .filter(|id| after.is_none_or(|after| *id > after))
        .take(pagination.fetch_limit() as usize)
        .collect();
    Ok(Json(CursorPage::new(rows, &pagination, |id| *id)?))
}

fn app() -> Router {
    Router::new()
        .route("/valid", post(valid_json))
        .route("/json", post(api_json))
        .route("/query", get(api_query))
        .route("/valid-query", get(valid_query))
        .route("/numbers", get(numbers))
        .route("/large", get(large))
        .route("/feed", get(feed))
        .route(
            "/busy",
            get(|| async { AppError::TooManyRequests("slow down".into()) }),
        )
        .route(
            "/broken",
            get(|| async { AppError::Internal("db password".into()) }),
        )
        .layer(DefaultBodyLimit::max(1024))
}

async fn send(request: Request<Body>) -> (StatusCode, Value) {
    let response = app().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, body)
}

async fn post_as(path: &str, content_type: &str, body: &str) -> (StatusCode, Value) {
    send(
        Request::post(path)
            .header(CONTENT_TYPE, content_type)
            .body(Body::from(body.to_owned()))
            .unwrap(),
    )
    .await
}

async fn signup(body: &str) -> (StatusCode, Value) {
    post_as("/valid", "application/json", body).await
}

async fn fetch(path: &str) -> (StatusCode, Value) {
    send(Request::get(path).body(Body::empty()).unwrap()).await
}

#[tokio::test]
async fn valid_bodies_reach_the_handler() {
    let (status, body) =
        signup(r#"{"email":"a@b.co","display_name":"Ada","addresses":[{"city":"Rio"}]}"#).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "a@b.co|Ada|1");
}

#[tokio::test]
async fn all_rule_failures_come_back_together() {
    let (status, body) =
        signup(r#"{"email":"nope","display_name":"","addresses":[{"city":"Rio"},{"city":"x"}]}"#)
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body,
        json!({
            "code": "validation_error",
            "message": "addresses.1.city must have a length of at least 2 (and 2 more errors)",
            "errors": {
                "addresses.1.city": [{
                    "code": "length",
                    "message": "addresses.1.city must have a length of at least 2"
                }],
                "display_name": [{
                    "code": "length",
                    "message": "display_name must have a length between 1 and 5"
                }],
                "email": [{
                    "code": "email",
                    "message": "email must be a valid email address"
                }]
            }
        })
    );
}

#[tokio::test]
async fn shape_failures_point_at_the_field() {
    for (body, field, code) in [
        (r#"{"display_name":"A"}"#, "email", "required"),
        (r#"{"email":5,"display_name":"A"}"#, "email", "invalid"),
        (
            r#"{"email":"a@b.co","display_name":"A","is_admin":true}"#,
            "is_admin",
            "unknown",
        ),
        (
            r#"{"email":"a@b.co","email":"a@b.co","display_name":"A"}"#,
            "email",
            "duplicate",
        ),
        (
            r#"{"email":"a@b.co","display_name":"A","addresses":[{}]}"#,
            "addresses.0.city",
            "required",
        ),
        (
            r#"{"email":"a@b.co","display_name":"A","addresses":[{"city":"Rio","zip":1}]}"#,
            "addresses.0.zip",
            "unknown",
        ),
    ] {
        let (status, response) = signup(body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(response["code"], "validation_error", "{body}");
        assert_eq!(response["errors"][field][0]["code"], code, "{response}");
        assert_eq!(response["errors"].as_object().unwrap().len(), 1, "{body}");
    }
}

#[tokio::test]
async fn rejected_keys_are_truncated_and_expected_fields_stay_private() {
    let key = "k".repeat(300);
    let (_, body) = signup(&format!(r#"{{"{key}":1}}"#)).await;
    let field = body["errors"].as_object().unwrap().keys().next().unwrap();
    assert_eq!(field.len(), 64);
    assert!(!body.to_string().contains("display_name"));
}

#[tokio::test]
async fn unreadable_bodies_have_no_field_errors() {
    for body in ["{not json", "", r#"{"email":"#, "[]", "{} trailing"] {
        let (status, response) = signup(body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(response["code"], "validation_error", "{body}");
    }
    let (_, response) = signup("{not json").await;
    assert!(response.get("errors").is_none());
    let (status, _) = post_as("/json", "application/json", "{} trailing").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn content_type_and_size_are_enforced() {
    for content_type in [
        "application/json; charset=utf-8",
        "Application/JSON",
        "application/problem+json",
    ] {
        assert_eq!(
            post_as("/json", content_type, "{}").await.0,
            StatusCode::OK,
            "{content_type}"
        );
    }
    for content_type in ["text/plain", "application/jsonp", "text/x+json"] {
        assert_eq!(
            post_as("/json", content_type, "{}").await.0,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "{content_type}"
        );
    }
    let (status, body) = post_as("/json", "application/json", &"1".repeat(2000)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["code"], "payload_too_large");
}

#[tokio::test]
async fn queries_use_the_same_error_format() {
    assert_eq!(fetch("/query?search=a%20b").await.1, "a b");
    let (status, body) = fetch("/query").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["errors"]["search"][0]["code"], "required");
    assert_eq!(
        fetch("/valid-query?search=ab").await.1["errors"]["search"][0]["code"],
        "length"
    );
    assert_eq!(fetch("/valid-query?search=abc").await.0, StatusCode::OK);
}

#[tokio::test]
async fn numbered_pages_carry_their_totals() {
    let (_, body) = fetch("/numbers?page=3&per_page=20&other=1").await;
    assert_eq!(body["data"], json!(["40", "41", "42", "43", "44"]));
    assert_eq!(
        body["meta"],
        json!({"page": 3, "per_page": 20, "total": 45, "last_page": 3})
    );
    let (_, body) = fetch("/numbers").await;
    assert_eq!(body["data"].as_array().unwrap().len(), 20);
    let (status, body) = fetch(&format!("/numbers?page={}", u32::MAX)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"], json!([]));
    assert_eq!(fetch("/large?page=2").await.1, "50:50");
    assert_eq!(fetch("/large?per_page=500").await.1, "500:0");
}

#[tokio::test]
async fn invalid_page_parameters_are_field_errors() {
    for (query, field) in [
        ("page=0", "page"),
        ("page=abc", "page"),
        ("page=-1", "page"),
        ("page=4294967296", "page"),
        ("page=1&page=2", "page"),
        ("per_page=0", "per_page"),
        ("per_page=101", "per_page"),
    ] {
        let (status, body) = fetch(&format!("/numbers?{query}")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{query}");
        assert!(body["errors"][field].is_array(), "{query}: {body}");
    }
}

#[tokio::test]
async fn cursors_walk_every_row_once() {
    let mut seen = Vec::new();
    let mut path = "/feed".to_owned();
    for _ in 0..3 {
        let (status, body) = fetch(&path).await;
        assert_eq!(status, StatusCode::OK);
        seen.extend(
            body["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap()),
        );
        match body["next_cursor"].as_str() {
            Some(cursor) => path = format!("/feed?cursor={cursor}"),
            None => break,
        }
    }
    assert_eq!(seen, [1, 2, 3, 4, 5]);
    assert_eq!(
        fetch("/feed?per_page=5").await.1["next_cursor"],
        Value::Null
    );
    let long = "A".repeat(2000);
    for cursor in ["%25%25", "bm9wZQ", long.as_str()] {
        let (status, body) = fetch(&format!("/feed?cursor={cursor}")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["errors"]["cursor"][0]["code"], "invalid");
    }
}

#[tokio::test]
async fn responses_keep_the_existing_contract() {
    let response = app()
        .oneshot(Request::get("/busy").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["retry-after"], "60");
    let (status, body) = fetch("/broken").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        body,
        json!({"code": "internal_error", "message": "internal server error"})
    );
}
