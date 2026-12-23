//! Ingestion and answering, black box. Runs the real `rag` program: migrate, serve and worker, against a real Postgres and
//! a stub model server. DATABASE_URL must name a superuser.

// clippy.toml allows these in #[test] functions, but not in the helpers they share.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection, PgPool};

#[derive(Clone)]
struct Stub {
    status: Arc<AtomicU16>,
    delay_ms: Arc<AtomicUsize>,
    calls: Arc<AtomicUsize>,
    /// What the chat model writes, one item per token. "HANG" never ends, "BREAK" cuts
    /// the connection.
    reply: Arc<Mutex<Vec<&'static str>>>,
    last_prompt: Arc<Mutex<String>>,
}

async fn chat(State(stub): State<Stub>, Json(body): Json<Value>) -> Response {
    let status = StatusCode::from_u16(stub.status.load(Ordering::SeqCst)).unwrap();
    if status != StatusCode::OK {
        return status.into_response();
    }
    *stub.last_prompt.lock().unwrap() = body["messages"].to_string();
    let tokens = stub.reply.lock().unwrap().clone();
    let parts = stream::iter(tokens.into_iter().chain(["END"])).then(|token| async move {
        match token {
            "HANG" => std::future::pending().await,
            "BREAK" => Err(std::io::Error::other("cut")),
            "END" => Ok("data: [DONE]\n\n".to_owned()),
            text => Ok(format!(
                "data: {}\n\n",
                json!({ "choices": [{ "delta": { "content": text } }] })
            )),
        }
    });
    Body::from_stream(parts).into_response()
}

async fn embeddings(
    State(stub): State<Stub>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    stub.calls.fetch_add(1, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(
        stub.delay_ms.load(Ordering::SeqCst) as u64
    ))
    .await;
    let status = StatusCode::from_u16(stub.status.load(Ordering::SeqCst)).unwrap();
    let count = body["input"].as_array().unwrap().len();
    let data: Vec<Value> = (0..count)
        .map(|i| json!({ "index": i, "embedding": vec![0.5; 768] }))
        .collect();
    (status, Json(json!({ "data": data })))
}

/// A program that is killed when the test ends, even by a panic.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

struct Stack {
    db: PgPool,
    stub: Stub,
    env: Vec<(&'static str, String)>,
    data: PathBuf,
    api: String,
    http: reqwest::Client,
    cookie: String,
    _server: Program,
}

/// `migrate` changes roles, which all databases share, so only one may run at a time.
static MIGRATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn rag(command: &str, env: &[(&'static str, String)]) -> Program {
    let child = Command::new(env!("CARGO_BIN_EXE_rag"))
        .arg(command)
        .envs(env.iter().map(|(name, value)| (*name, value)))
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    Program(child)
}

impl Stack {
    async fn start(name: &str) -> Self {
        let admin_url = std::env::var("DATABASE_URL").expect("DATABASE_URL");
        let database = format!("rag_blackbox_{name}");
        let mut admin = PgConnection::connect(&admin_url).await.unwrap();
        for sql in [
            format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"),
            format!("CREATE DATABASE {database}"),
        ] {
            admin.execute(AssertSqlSafe(sql)).await.unwrap();
        }
        let url = |user: Option<(&str, &str)>| {
            let mut url = url::Url::parse(&admin_url).unwrap();
            url.set_path(&database);
            if let Some((name, password)) = user {
                url.set_username(name).unwrap();
                url.set_password(Some(password)).unwrap();
            }
            url.to_string()
        };

        let stub = Stub {
            status: Arc::new(AtomicU16::new(200)),
            delay_ms: Arc::default(),
            calls: Arc::default(),
            reply: Arc::default(),
            last_prompt: Arc::default(),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let model_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let models = Router::new()
            .route("/v1/embeddings", post(embeddings))
            .route("/v1/chat/completions", post(chat))
            .with_state(stub.clone());
        tokio::spawn(async move { axum::serve(listener, models).await.unwrap() });

        let data = std::env::temp_dir().join("rag-tests").join(&database);
        std::fs::remove_dir_all(&data).ok();
        let port = free_port();
        let origin = format!("http://localhost:{port}");
        let env = vec![
            ("RAG_OWNER_DATABASE_URL", url(None)),
            ("RAG_APP_DATABASE_URL", url(Some(("rag_app", "app-test")))),
            (
                "RAG_SYSTEM_DATABASE_URL",
                url(Some(("rag_system", "system-test"))),
            ),
            ("RAG_LISTEN", format!("127.0.0.1:{port}")),
            ("RAG_PUBLIC_URL", origin.clone()),
            ("RAG_MODEL_URL", model_url),
            ("RAG_DATA_DIR", data.to_str().unwrap().to_owned()),
        ];
        {
            let _one = MIGRATE.lock().await;
            assert!(rag("migrate", &env).0.wait().unwrap().success());
        }
        let server = rag("serve", &env);
        let api = format!("http://127.0.0.1:{port}");
        let http = reqwest::Client::new();
        for attempt in 0.. {
            if http.get(format!("{api}/health/ready")).send().await.is_ok() {
                break;
            }
            assert!(attempt < 100, "the server did not start");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let created = http
            .post(format!("{api}/api/setup"))
            .header("origin", &origin)
            .json(&json!({ "email": "a@b.example", "password": "a long password" }))
            .send()
            .await
            .unwrap();
        let cookie = created.headers()["set-cookie"].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let db = PgPool::connect(&url(None)).await.unwrap();
        Self {
            db,
            stub,
            env,
            data,
            api,
            http,
            cookie,
            _server: server,
        }
    }

    fn worker(&self) -> Program {
        rag("worker", &self.env)
    }

    async fn upload(&self, name: &str, pdf: Vec<u8>) -> String {
        let response = self
            .http
            .post(format!("{}/api/documents?name={name}", self.api))
            .header("origin", self.api.replace("127.0.0.1", "localhost"))
            .header("cookie", &self.cookie)
            .body(pdf)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 202);
        response.json::<Value>().await.unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn until(&self, id: &str, wanted: &[&str]) -> Value {
        for _ in 0..300 {
            let document: Value = self
                .http
                .get(format!("{}/api/documents/{id}", self.api))
                .header("cookie", &self.cookie)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if wanted.contains(&document["status"].as_str().unwrap()) {
                return document;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the document never became {wanted:?}");
    }

    async fn ask_raw(&self, body: Value) -> reqwest::Response {
        self.http
            .post(format!("{}/api/ask", self.api))
            .header("origin", self.api.replace("127.0.0.1", "localhost"))
            .header("cookie", &self.cookie)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    /// All events of one answer.
    async fn ask(&self, body: Value) -> Vec<Value> {
        let text = self.ask_raw(body).await.text().await.unwrap();
        let events: Vec<Value> = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(|data| serde_json::from_str(data).unwrap())
            .collect();
        let ends = events
            .iter()
            .filter(|e| e["type"] == "done" || e["type"] == "error")
            .count();
        assert_eq!(ends, 1, "exactly one end: {events:?}");
        events
    }

    fn reply(&self, tokens: &[&'static str]) {
        *self.stub.reply.lock().unwrap() = tokens.to_vec();
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.db).await.unwrap()
    }

    async fn stop(self) {
        self.db.close().await;
        std::fs::remove_dir_all(&self.data).unwrap();
    }
}

fn pdf(pages: &[&str]) -> Vec<u8> {
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 4 + i * 2))
        .collect();
    let mut out = format!(
        "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
         2 0 obj<</Type/Pages/Kids[{kids}]/Count {}>>endobj\n\
         3 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n",
        pages.len()
    );
    for (i, text) in pages.iter().enumerate() {
        let content = format!("BT /F1 11 Tf 50 700 Td ({text}) Tj ET");
        out += &format!(
            "{} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R>>endobj\n\
             {} 0 obj<</Length {}>>stream\n{content}\nendstream endobj\n",
            4 + i * 2,
            5 + i * 2,
            5 + i * 2,
            content.len()
        );
    }
    (out + "trailer<</Root 1 0 R>>\n%%EOF").into_bytes()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_worker_loses_nothing_and_duplicates_nothing() {
    let stack = Stack::start("killed").await;
    stack.stub.delay_ms.store(60_000, Ordering::SeqCst);
    let id = stack
        .upload("a.pdf", pdf(&["first page text", "second page text"]))
        .await;

    let first = stack.worker();
    for _ in 0..200 {
        if stack.stub.calls.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        stack.stub.calls.load(Ordering::SeqCst),
        1,
        "the worker is mid-job"
    );
    drop(first); // Kills the process.
    assert_eq!(stack.count("SELECT count(*) FROM chunks").await, 0);
    assert_eq!(stack.count("SELECT count(*) FROM jobs").await, 1);

    stack.stub.delay_ms.store(0, Ordering::SeqCst);
    // Instead of waiting a minute for the lease to run out.
    stack
        .db
        .execute("UPDATE jobs SET locked_until = now()")
        .await
        .unwrap();
    let _second = stack.worker();
    let document = stack.until(&id, &["ready", "failed"]).await;
    assert_eq!(
        (&document["status"], &document["page_count"]),
        (&json!("ready"), &json!(2))
    );
    assert_eq!(stack.count("SELECT count(*) FROM chunks").await, 2);

    // Running the same document again replaces its chunks.
    stack.db.execute("DELETE FROM jobs; UPDATE documents SET status = 'pending'; INSERT INTO jobs (document_id, tenant_id) SELECT id, tenant_id FROM documents").await.unwrap();
    stack.until(&id, &["ready"]).await;
    assert_eq!(stack.count("SELECT count(*) FROM chunks").await, 2);
    stack.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_have_a_reason_and_outages_are_retried() {
    let stack = Stack::start("failures").await;
    let _worker = stack.worker();
    for (name, file, code) in [
        (
            "broken.pdf",
            b"%PDF-1.7 nonsense".to_vec(),
            "unreadable_file",
        ),
        ("scan.pdf", pdf(&["", ""]), "no_text_found"),
        ("latin1.txt", b"Caf\xe9".to_vec(), "unreadable_file"),
        (
            "broken.docx",
            b"PK\x03\x04 nonsense".to_vec(),
            "unreadable_file",
        ),
    ] {
        let id = stack.upload(name, file).await;
        let document = stack.until(&id, &["ready", "failed"]).await;
        assert_eq!(
            (&document["status"], &document["error_code"]),
            (&json!("failed"), &json!(code))
        );
    }
    assert_eq!(stack.count("SELECT count(*) FROM jobs").await, 0);

    // An outage keeps the job for later instead of failing the document.
    stack.stub.status.store(503, Ordering::SeqCst);
    let id = stack.upload("good.pdf", pdf(&["some text"])).await;
    for _ in 0..200 {
        if stack
            .count("SELECT count(*) FROM jobs WHERE attempts = 1 AND run_after > now()")
            .await
            == 1
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        stack.stub.calls.load(Ordering::SeqCst),
        3,
        "retried inside the attempt"
    );
    stack.stub.status.store(200, Ordering::SeqCst);
    stack
        .db
        .execute("UPDATE jobs SET run_after = now()")
        .await
        .unwrap();
    stack.until(&id, &["ready"]).await;

    // A refusal, such as an unknown model, is not retried.
    stack.stub.status.store(404, Ordering::SeqCst);
    let id = stack.upload("other.pdf", pdf(&["other text"])).await;
    let document = stack.until(&id, &["failed", "ready"]).await;
    assert_eq!(document["error_code"], "model_rejected");
    stack.stop().await;
}

fn shown(events: &[Value]) -> String {
    events
        .iter()
        .filter(|e| e["type"] == "token")
        .filter_map(|e| e["text"].as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_cite_stored_text_and_failures_are_not_answers() {
    let stack = Stack::start("answers").await;
    let question = json!({ "question": "How heavy is it?" });

    // No documents: the model is not asked, because anything it said would be made up.
    stack.reply(&["Made up"]);
    let events = stack.ask(question.clone()).await;
    assert!(shown(&events).contains("couldn't find"));
    assert_eq!(events.last().unwrap()["verdict"], "not_found");
    assert_eq!(*stack.stub.last_prompt.lock().unwrap(), "");

    let _worker = stack.worker();
    let document = stack
        .upload("scale.pdf", pdf(&["It weighs 340 grams."]))
        .await;
    stack.until(&document, &["ready"]).await;

    // [7] matches no passage and must reach neither the screen nor the database.
    stack.reply(&["It weighs ", "340 g [", "1] [7", "]."]);
    let events = stack.ask(question.clone()).await;
    assert_eq!(shown(&events), "It weighs 340 g [1] .");
    let citation = &events[events.len() - 2]["items"][0];
    assert_eq!(
        (&citation["document_id"], &citation["page"]),
        (&json!(document), &json!(1))
    );
    assert!(citation["quote"].as_str().unwrap().contains("340 grams"));
    let conversation = events[0]["conversation_id"].clone();

    // A follow-up sees the earlier question, and never the earlier answer.
    stack.reply(&["It is light [1]."]);
    stack
        .ask(json!({ "question": "And how large?", "conversation_id": conversation }))
        .await;
    let prompt = stack.stub.last_prompt.lock().unwrap().clone();
    assert!(
        prompt.contains("How heavy is it?") && !prompt.contains("340 g ["),
        "{prompt}"
    );

    for (tokens, status, code) in [
        (vec!["[1]"], 200, "unusable_answer"),
        (vec!["It wei", "BREAK"], 200, "model_unavailable"),
        (vec![], 503, "model_unavailable"),
        (vec![], 404, "model_unavailable"),
    ] {
        stack.reply(&tokens);
        stack.stub.status.store(status, Ordering::SeqCst);
        let events = stack.ask(question.clone()).await;
        let last = events.last().unwrap();
        assert_eq!(
            (&last["type"], &last["code"]),
            (&json!("error"), &json!(code))
        );
        assert!(!shown(&events).contains("couldn't find"));
    }
    stack.stub.status.store(200, Ordering::SeqCst);
    assert_eq!(
        stack
            .count("SELECT count(*) FROM messages WHERE status = 'failed'")
            .await,
        4
    );

    // Deleting a document takes its quotes along.
    assert_eq!(stack.count("SELECT count(*) FROM citations").await, 2);
    stack.db.execute("DELETE FROM documents").await.unwrap();
    assert_eq!(stack.count("SELECT count(*) FROM citations").await, 0);
    stack.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_mid_answer_stops_the_model_and_keeps_the_text() {
    let stack = Stack::start("leaving").await;
    let _worker = stack.worker();
    let id = stack
        .upload("scale.pdf", pdf(&["It weighs 340 grams."]))
        .await;
    stack.until(&id, &["ready"]).await;
    stack.reply(&["It weighs", "HANG"]);
    let mut response = stack.ask_raw(json!({ "question": "How heavy?" })).await;
    let mut seen = String::new();
    while !seen.contains("It weighs") {
        seen += std::str::from_utf8(&response.chunk().await.unwrap().unwrap()).unwrap();
    }
    drop(response);
    for _ in 0..100 {
        if stack.count("SELECT count(*) FROM messages WHERE status = 'cancelled' AND content = 'It weighs'").await == 1 {
            return stack.stop().await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the cancelled answer was not saved");
}
