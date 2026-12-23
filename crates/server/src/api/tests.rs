use std::{path::PathBuf, sync::Arc};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Semaphore;
use tower::ServiceExt;

use super::{AppState, router};
use crate::{
    config::ModelConfig,
    db::{MIGRATOR, tests as db_tests},
    providers::{
        files::{Files, MAX_FILE_SIZE},
        models::Models,
    },
};

const ORIGIN: &str = "http://localhost:8080";
const PASSWORD: &str = "correct horse battery";

/// One folder per test, named after its database.
fn data_dir(owner: &PgPool) -> PathBuf {
    let options = owner.connect_options();
    std::env::temp_dir()
        .join("rag-tests")
        .join(options.get_database().unwrap())
}

fn stored_files(owner: &PgPool) -> usize {
    let Ok(tenants) = std::fs::read_dir(data_dir(owner)) else {
        return 0;
    };
    tenants
        .map(|tenant| std::fs::read_dir(tenant.unwrap().path()).unwrap().count())
        .sum()
}

async fn app(owner: &PgPool) -> Router {
    app_with(owner, None).await
}

async fn app_with(owner: &PgPool, web: Option<Router>) -> Router {
    let (db, system) = db_tests::databases(owner).await;
    router(
        AppState {
            db,
            system,
            files: Files::open(data_dir(owner)).await.unwrap(),
            // Nothing listens there, so a test that reaches the model by mistake fails.
            models: Arc::new(
                Models::new(ModelConfig {
                    url: "http://127.0.0.1:9/v1".into(),
                    api_key: None,
                    embedding_model: "none".into(),
                    chat_model: "none".into(),
                    context_tokens: 4096,
                })
                .unwrap(),
            ),
            answering: Arc::new(Semaphore::new(1)),
            origin: ORIGIN.into(),
        },
        web,
    )
}

async fn send(app: &Router, method: &str, path: &str, cookie: &str, body: Value) -> Response {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

async fn json_body(response: Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap()
}

fn login(password: &str) -> Value {
    json!({ "email": " Owner@Example.com", "password": password })
}

/// The full Set-Cookie value, and the part a browser would send back.
fn cookie(response: &Response) -> (String, String) {
    let full = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_owned();
    let pair = full.split(';').next().unwrap().to_owned();
    (full, pair)
}

async fn status(app: &Router, method: &str, path: &str, cookie: &str, body: Value) -> StatusCode {
    send(app, method, path, cookie, body).await.status()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn owner_signs_up_once_then_logs_in_and_out(owner: PgPool) {
    let app = app(&owner).await;
    let none = Value::Null;
    assert_eq!(
        status(&app, "GET", "/api/me", "", none.clone()).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status(&app, "POST", "/api/setup", "", login("too short")).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let created = send(&app, "POST", "/api/setup", "", login(PASSWORD)).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let (full, first) = cookie(&created);
    for attribute in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/"] {
        assert!(full.contains(attribute), "{full}");
    }
    assert_eq!(
        status(&app, "POST", "/api/setup", "", login(PASSWORD)).await,
        StatusCode::CONFLICT
    );

    let me = json_body(send(&app, "GET", "/api/me", &first, none.clone()).await).await;
    assert_eq!(me, json!({ "email": "owner@example.com", "role": "owner" }));

    let logged_in = send(&app, "POST", "/api/login", "", login(PASSWORD)).await;
    assert_eq!(logged_in.status(), StatusCode::NO_CONTENT);
    let (_, second) = cookie(&logged_in);

    // Logging out ends that session on the server, not only in the browser.
    assert_eq!(
        status(&app, "POST", "/api/logout", &second, none.clone()).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status(&app, "GET", "/api/me", &second, none.clone()).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status(&app, "GET", "/api/me", &first, none.clone()).await,
        StatusCode::OK
    );

    sqlx::query("UPDATE sessions SET expires_at = now()")
        .execute(&owner)
        .await
        .unwrap();
    assert_eq!(
        status(&app, "GET", "/api/me", &first, none).await,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn simultaneous_setups_create_one_owner(owner: PgPool) {
    let (one, two) = (app(&owner).await, app(&owner).await);
    let (one, two) = tokio::join!(
        status(
            &one,
            "POST",
            "/api/setup",
            "",
            json!({ "email": "a@x.example", "password": PASSWORD })
        ),
        status(
            &two,
            "POST",
            "/api/setup",
            "",
            json!({ "email": "b@x.example", "password": PASSWORD })
        ),
    );
    let mut both = [one, two];
    both.sort();
    assert_eq!(both, [StatusCode::CREATED, StatusCode::CONFLICT]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn wrong_password_and_unknown_email_look_the_same(owner: PgPool) {
    let app = app(&owner).await;
    send(&app, "POST", "/api/setup", "", login(PASSWORD)).await;
    let mut bodies = Vec::new();
    for body in [
        login("wrong password here"),
        json!({ "email": "x@y.example", "password": PASSWORD }),
    ] {
        let response = send(&app, "POST", "/api/login", "", body).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        let mut body = json_body(response).await;
        assert!(body["request_id"].take().is_string());
        bodies.push(body);
    }
    assert_eq!(bodies[0], bodies[1]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn state_changes_need_our_origin(owner: PgPool) {
    let app = app(&owner).await;
    for origin in [
        None,
        Some("https://evil.example"),
        Some("null"),
        Some("http://localhost:8080.evil.example"),
    ] {
        let mut request =
            Request::post("/api/setup").header(header::CONTENT_TYPE, "application/json");
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        let request = request
            .body(Body::from(login(PASSWORD).to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin:?}");
    }
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&owner)
        .await
        .unwrap();
    assert_eq!(users, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn documents_are_private_and_limited_to_the_tenant(owner: PgPool) {
    let app = app(&owner).await;
    assert_eq!(
        status(&app, "GET", "/api/documents", "", Value::Null).await,
        StatusCode::UNAUTHORIZED
    );

    let (_, session) = cookie(&send(&app, "POST", "/api/setup", "", login(PASSWORD)).await);
    db_tests::tenant_with_data(&owner, "someone else").await;
    let list = json_body(send(&app, "GET", "/api/documents", &session, Value::Null).await).await;
    assert_eq!(list, json!([]));

    sqlx::query(
        "INSERT INTO documents (tenant_id, name, source_kind, content_hash)
         SELECT tenant_id, 'mine.pdf', 'upload', 'h' FROM memberships WHERE role = 'owner'",
    )
    .execute(&owner)
    .await
    .unwrap();
    let list = json_body(send(&app, "GET", "/api/documents", &session, Value::Null).await).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["name"], "mine.pdf");
}

/// A broken database must not look like an empty document list.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_database_failure_is_an_error_without_details(owner: PgPool) {
    let app = app(&owner).await;
    let (_, session) = cookie(&send(&app, "POST", "/api/setup", "", login(PASSWORD)).await);
    sqlx::query("ALTER TABLE documents RENAME TO gone")
        .execute(&owner)
        .await
        .unwrap();
    let response = send(&app, "GET", "/api/documents", &session, Value::Null).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let body = json_body(response).await;
    assert_eq!(body["code"], "internal");
    assert!(!body.to_string().contains("documents"), "{body}");
}

async fn upload(app: &Router, name: &str, session: &str, body: impl Into<Body>) -> Response {
    let request = Request::post(format!("/api/documents?name={name}"))
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, session)
        .body(body.into())
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn upload_retry_and_delete_leave_nothing_behind(owner: PgPool) {
    let app = app(&owner).await;
    let (_, session) = cookie(&send(&app, "POST", "/api/setup", "", login(PASSWORD)).await);

    let created = upload(&app, "a.pdf", &session, "%PDF-1.7 content").await;
    assert_eq!(created.status(), StatusCode::ACCEPTED);
    let id = json_body(created).await["id"].as_str().unwrap().to_owned();
    let path = format!("/api/documents/{id}");
    let document = json_body(send(&app, "GET", &path, &session, Value::Null).await).await;
    assert_eq!(
        (&document["name"], &document["status"]),
        (&json!("a.pdf"), &json!("pending"))
    );

    let file = send(&app, "GET", &format!("{path}/file"), &session, Value::Null).await;
    assert_eq!(file.headers()[header::CONTENT_TYPE], "application/pdf");
    assert_eq!(
        to_bytes(file.into_body(), 100).await.unwrap(),
        "%PDF-1.7 content"
    );
    // A stored web page exists, but must not be served from our own address.
    let tenant = std::fs::read_dir(data_dir(&owner))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    std::fs::write(tenant.path().join(&id), "<script>").unwrap();
    assert_eq!(
        status(&app, "GET", &format!("{path}/file"), &session, Value::Null).await,
        StatusCode::NOT_FOUND
    );

    // The same content again, and files that are too large or not what their name says.
    let mut large = vec![b'x'; MAX_FILE_SIZE + 1];
    large[..5].copy_from_slice(b"%PDF-");
    for (body, expected) in [
        (Body::from("%PDF-1.7 content"), StatusCode::CONFLICT),
        (Body::from("MZ not a pdf"), StatusCode::UNPROCESSABLE_ENTITY),
        (Body::from("%PD"), StatusCode::UNPROCESSABLE_ENTITY),
        (Body::empty(), StatusCode::UNPROCESSABLE_ENTITY),
        (Body::from(large), StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        assert_eq!(
            upload(&app, "b.pdf", &session, body).await.status(),
            expected
        );
    }
    for (name, body) in [
        ("b.txt", "bin\0ary"),
        ("b.txt", ""),
        ("b.docx", "%PDF-1.7 content"),
        ("b.exe", "text"),
    ] {
        assert_eq!(
            upload(&app, name, &session, body).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name}"
        );
    }
    assert_eq!(stored_files(&owner), 1, "refused uploads leave no file");

    // Text is accepted, but like a web page it is never served back.
    let notes = upload(&app, "notes.MD", &session, "# Notes").await;
    assert_eq!(notes.status(), StatusCode::ACCEPTED);
    let notes = json_body(notes).await["id"].as_str().unwrap().to_owned();
    let notes = format!("/api/documents/{notes}");
    assert_eq!(
        status(&app, "GET", &format!("{notes}/file"), &session, Value::Null).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(&app, "DELETE", &notes, &session, Value::Null).await,
        StatusCode::NO_CONTENT
    );

    let retry = format!("{path}/retry");
    assert_eq!(
        status(&app, "POST", &retry, &session, Value::Null).await,
        StatusCode::CONFLICT
    );
    // What the worker does when it gives up.
    sqlx::query("UPDATE documents SET status = 'failed', error_code = 'x'")
        .execute(&owner)
        .await
        .unwrap();
    sqlx::query("DELETE FROM jobs")
        .execute(&owner)
        .await
        .unwrap();
    assert_eq!(
        status(&app, "POST", &retry, &session, Value::Null).await,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        status(&app, "POST", &retry, &session, Value::Null).await,
        StatusCode::CONFLICT
    );

    assert_eq!(
        status(&app, "DELETE", &path, &session, Value::Null).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status(&app, "DELETE", &path, &session, Value::Null).await,
        StatusCode::NOT_FOUND
    );
    let left: i64 =
        sqlx::query_scalar("SELECT (SELECT count(*) FROM documents) + (SELECT count(*) FROM jobs)")
            .fetch_one(&owner)
            .await
            .unwrap();
    assert_eq!((left, stored_files(&owner)), (0, 0));
    std::fs::remove_dir_all(data_dir(&owner)).unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn another_tenants_document_does_not_exist_and_viewers_cannot_write(owner: PgPool) {
    let app = app(&owner).await;
    let (_, session) = cookie(&send(&app, "POST", "/api/setup", "", login(PASSWORD)).await);
    db_tests::tenant_with_data(&owner, "someone else").await;
    let other: uuid::Uuid = sqlx::query_scalar("SELECT id FROM documents")
        .fetch_one(&owner)
        .await
        .unwrap();
    let path = format!("/api/documents/{other}");
    for (method, path) in [
        ("GET", path.clone()),
        ("DELETE", path.clone()),
        ("GET", format!("{path}/file")),
        ("POST", format!("{path}/retry")),
        ("GET", "/api/documents/1".into()),
    ] {
        assert_eq!(
            status(&app, method, &path, &session, Value::Null).await,
            StatusCode::NOT_FOUND
        );
    }
    let link = json!({ "url": "https://example.com/a" });
    assert_eq!(
        status(&app, "POST", "/api/documents/url", &session, link.clone()).await,
        StatusCode::ACCEPTED
    );
    for url in [
        "file:///etc/passwd",
        "https://user:pass@example.com",
        "example.com",
    ] {
        let body = json!({ "url": url });
        assert_eq!(
            status(&app, "POST", "/api/documents/url", &session, body).await,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    sqlx::query("UPDATE memberships SET role = 'viewer'")
        .execute(&owner)
        .await
        .unwrap();
    assert_eq!(
        status(&app, "GET", "/api/documents", &session, Value::Null).await,
        StatusCode::OK
    );
    assert_eq!(
        status(&app, "POST", "/api/documents/url", &session, link).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&app, "DELETE", &path, &session, Value::Null).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        upload(&app, "a.pdf", &session, "%PDF-1").await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(stored_files(&owner), 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn conversations_are_private_to_their_user(owner: PgPool) {
    let app = app(&owner).await;
    let (_, session) = cookie(&send(&app, "POST", "/api/setup", "", login(PASSWORD)).await);
    // A colleague in the same tenant, so row-level security does not hide the rows.
    sqlx::query(
        "WITH u AS (INSERT INTO users (email, password_hash) VALUES ('b@x', 'x') RETURNING id),
              m AS (INSERT INTO memberships SELECT tenant_id, u.id, 'member' FROM memberships, u RETURNING *),
              c AS (INSERT INTO conversations (tenant_id, user_id, title)
                    SELECT tenant_id, user_id, 'private' FROM m RETURNING *)
         INSERT INTO messages (tenant_id, conversation_id, role, content, status)
         SELECT tenant_id, id, 'assistant', 'private', 'complete' FROM c",
    )
    .execute(&owner)
    .await
    .unwrap();
    sqlx::query("INSERT INTO query_traces (tenant_id, message_id, stage, duration_ms, detail) SELECT tenant_id, id, 'x', 1, '{}' FROM messages")
        .execute(&owner)
        .await
        .unwrap();
    let (conversation, message): (uuid::Uuid, uuid::Uuid) =
        sqlx::query_as("SELECT conversation_id, id FROM messages")
            .fetch_one(&owner)
            .await
            .unwrap();

    let list =
        json_body(send(&app, "GET", "/api/conversations", &session, Value::Null).await).await;
    assert_eq!(list, json!([]));
    let path = format!("/api/conversations/{conversation}");
    let ask = json!({ "question": "q", "conversation_id": conversation });
    for (method, path, body) in [
        ("GET", path.clone(), Value::Null),
        ("DELETE", path, Value::Null),
        ("GET", format!("/api/messages/{message}/trace"), Value::Null),
        ("POST", "/api/ask".into(), ask),
    ] {
        assert_eq!(
            status(&app, method, &path, &session, body).await,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let empty = json!({ "question": "  " });
    assert_eq!(
        status(&app, "POST", "/api/ask", &session, empty).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_web_app_is_served_without_hiding_api_errors(owner: PgPool) {
    let dir = data_dir(&owner).join("web");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("index.html"), "<script>1</script>").unwrap();
    let app = app_with(&owner, super::web::router(&dir).unwrap()).await;
    let get = async |path: &str| {
        let request = axum::http::Request::get(path)
            .body(axum::body::Body::empty())
            .unwrap();
        tower::ServiceExt::oneshot(app.clone(), request)
            .await
            .unwrap()
    };

    let page = get("/").await;
    assert_eq!(page.status(), 200);
    let policy = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(policy.contains("default-src 'none'"), "{policy}");

    for path in ["/api/nothing", "/api/documents/x/y/z"] {
        let missing = get(path).await;
        assert_eq!(missing.status(), 404);
        assert_eq!(
            missing.headers()["content-type"],
            "application/problem+json"
        );
    }
    assert_eq!(get("/../Cargo.toml").await.status(), 404);
    assert_eq!(get("/api/me").await.status(), 401);
}
