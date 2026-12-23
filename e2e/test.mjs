// The whole product in a real browser: `rag migrate`, `serve` and `worker` with Postgres,
// and a stub in place of the model server. Needs DATABASE_URL (a superuser), a built `rag`
// and a built web app; see AGENTS.md.

import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, before, test } from "node:test";
import pg from "pg";
import { chromium } from "playwright";

const root = path.resolve(import.meta.dirname, "..");
const rag = path.join(root, "target/debug", process.platform === "win32" ? "rag.exe" : "rag");
const base = "http://localhost:18080";
const owner = { email: "owner@example.com", password: "correct horse battery" };
const database = "rag_e2e";
const dataDir = mkdtempSync(path.join(tmpdir(), "rag-e2e-"));
const programs = [];
let admin, model, browser, context, page;
const problems = [];

/** Writes what the question asks for: "say: ..." or "slowly: ...". */
function startModel() {
  model = http.createServer((request, response) => {
    let body = "";
    request.on("data", (part) => (body += part));
    request.on("end", async () => {
      if (request.url.endsWith("/embeddings")) {
        const data = [JSON.parse(body).input].flat().map((_, index) => ({ index, embedding: Array(768).fill(0.5) }));
        return response.end(JSON.stringify({ data }));
      }
      if (!request.url.endsWith("/chat/completions")) return response.end('{"data":[]}');
      const question = JSON.parse(body).messages.at(-1).content.split("Question: ").at(-1);
      const [, pace, text] = /(say|slowly): ([\s\S]*)/.exec(question);
      for (const word of text.split(/(?<= )/)) {
        response.write(`data: ${JSON.stringify({ choices: [{ delta: { content: word } }] })}\n\n`);
        if (pace === "slowly") await new Promise((resolve) => setTimeout(resolve, 100));
      }
      response.end("data: [DONE]\n\n");
    });
  });
  return new Promise((resolve) => model.listen(0, "127.0.0.1", resolve));
}

/** A one-page PDF with a line of text. */
function pdf(text) {
  const stream = `BT /F1 12 Tf 72 720 Td (${text}) Tj ET`;
  const objects = [
    "<</Type/Catalog/Pages 2 0 R>>",
    "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
    `<</Length ${stream.length}>>\nstream\n${stream}\nendstream`,
    "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
  ];
  let out = "%PDF-1.4\n";
  const offsets = objects.map((object, i) => {
    const at = out.length;
    out += `${i + 1} 0 obj\n${object}\nendobj\n`;
    return at;
  });
  const xref = out.length;
  out += `xref\n0 6\n0000000000 65535 f \n${offsets.map((at) => `${String(at).padStart(10, "0")} 00000 n \n`).join("")}`;
  return Buffer.from(`${out}trailer\n<</Size 6/Root 1 0 R>>\nstartxref\n${xref}\n%%EOF\n`);
}

before(async () => {
  assert(process.env.DATABASE_URL, "DATABASE_URL is not set");
  admin = new pg.Client(process.env.DATABASE_URL);
  await admin.connect();
  await admin.query(`DROP DATABASE IF EXISTS ${database} WITH (FORCE)`);
  await admin.query(`CREATE DATABASE ${database}`);
  await startModel();

  const url = (user, password) => {
    const url = new URL(process.env.DATABASE_URL);
    url.pathname = database;
    if (user) [url.username, url.password] = [user, password];
    return url.href;
  };
  const env = {
    ...process.env,
    // The same passwords as crates/server/src/db/tests.rs: roles belong to the whole server.
    RAG_APP_DATABASE_URL: url("rag_app", "app-test"),
    RAG_SYSTEM_DATABASE_URL: url("rag_system", "system-test"),
    RAG_LISTEN: "127.0.0.1:18080",
    RAG_PUBLIC_URL: base,
    RAG_DATA_DIR: dataDir,
    RAG_WEB_DIR: path.join(root, "crates/web/dist"),
    RAG_MODEL_URL: `http://127.0.0.1:${model.address().port}/v1`,
  };
  const migrated = spawnSync(rag, ["migrate"], { env: { ...env, RAG_OWNER_DATABASE_URL: url() }, encoding: "utf8" });
  assert.equal(migrated.status, 0, migrated.stderr);
  for (const command of ["serve", "worker"]) programs.push(spawn(rag, [command], { env, stdio: "ignore" }));
  for (let tries = 0; ; tries++) {
    if (await fetch(`${base}/health/ready`).then((r) => r.ok, () => false)) break;
    assert(tries < 100, "the server did not start");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  browser = await chromium.launch();
  context = await browser.newContext();
  page = await context.newPage();
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (error) => problems.push(error.message));
  // The browser reports every blocked script or request here, and every failed request.
  // Only the question "am I signed in?" may fail.
  page.on("console", (message) => {
    if (message.type() === "error" && !message.location().url.endsWith("/api/me")) problems.push(message.text());
  });
});

after(async () => {
  await browser?.close();
  await Promise.all(programs.map((program) => new Promise((resolve) => program.once("exit", resolve) && program.kill())));
  model?.close();
  model?.closeAllConnections();
  await admin?.query(`DROP DATABASE IF EXISTS ${database} WITH (FORCE)`);
  await admin?.end();
  rmSync(dataDir, { recursive: true, force: true });
});

const ask = async (question) => {
  await page.fill("#chat-input", question);
  await page.press("#chat-input", "Enter");
};
const answered = () => page.waitForSelector("#chat-send");
const lastAnswer = () => page.locator("article").last();
const signIn = async (password) => {
  await page.fill("#login-email", owner.email);
  await page.fill("#login-password", password);
  await page.press("#login-password", "Enter");
};

test("create the owner, upload, ask, and open the citation, by keyboard", async () => {
  await page.goto(base);
  await page.waitForSelector("text=Create the owner account");
  await page.keyboard.type(owner.email); // the first field has the focus
  await page.keyboard.press("Tab");
  await page.keyboard.type(owner.password);
  await page.keyboard.press("Enter");
  await page.waitForSelector("text=Model ready");
  assert(await page.locator("#chat-input").isDisabled(), "asking needs a document");

  await page.setInputFiles("#file-upload-input", { name: "bad.pdf", mimeType: "application/pdf", buffer: Buffer.from("%PDF-1.4 cut off") });
  await page.waitForSelector("text=The file is damaged");
  await page.setInputFiles("#file-upload-input", { name: "buoy.pdf", mimeType: "application/pdf", buffer: pdf("The Zephyr buoy weighs 912 kilograms.") });
  await page.waitForSelector("text=1 page");
  await page.setInputFiles("#file-upload-input", { name: "notes.exe", mimeType: "text/plain", buffer: Buffer.from("x") });
  await page.waitForSelector("text=Only PDF, Word");

  await page.locator("#chat-input").focus();
  await page.keyboard.type("say: It weighs **912 kilograms** [1].");
  await page.keyboard.press("Enter");
  await answered();
  assert.equal(await lastAnswer().locator(".answer strong").innerText(), "912 kilograms");
  assert.equal(await page.locator("p[role=status].sr-only").innerText(), "Answer ready.");

  const link = lastAnswer().getByRole("link", { name: "[1] buoy.pdf, page 1" });
  await link.focus();
  const [opened] = await Promise.all([context.waitForEvent("page"), page.keyboard.press("Enter")]);
  await opened.close();
  const href = await link.getAttribute("href");
  assert.match(href, /#page=1$/);
  const file = await context.request.get(base + href.split("#")[0]);
  assert.equal(file.headers()["content-type"], "application/pdf");
  assert((await file.body()).subarray(0, 5).equals(Buffer.from("%PDF-")));
});

test("an answer without a source carries a warning", async () => {
  await ask("say: It weighs a lot.");
  await answered();
  await lastAnswer().getByText("This answer names no source").waitFor();
  assert.equal(await lastAnswer().locator(".sources").count(), 0);
});

test("model output cannot add scripts, images or script links", async () => {
  await ask("say: <img src=x onerror=alert(1)> ![x](https://evil.example/leak) [y](javascript:alert(1)) [1]");
  await answered();
  assert.equal(await lastAnswer().locator(".answer img, .answer script, .answer a").count(), 0);
  assert.match(await lastAnswer().locator(".answer").innerText(), /<img src=x/);
});

test("stopping keeps the partial answer, also after a reload", async () => {
  await ask(`slowly: ${"word ".repeat(200)}`);
  await lastAnswer().locator(".answer", { hasText: "word word" }).waitFor();
  // Opening the conversation that is already open must not cut the answer off.
  await page.locator("nav a").click();
  await page.click("#chat-stop");
  await lastAnswer().getByText("Stopped. This answer is incomplete.").waitFor();
  await answered();
  assert.match(page.url(), /#[0-9a-f-]{36}$/);

  await page.waitForTimeout(500); // the server notices the closed connection and saves
  await page.reload();
  await lastAnswer().getByText("Stopped. This answer is incomplete.").waitFor();
  assert.equal(await page.locator("article").count(), 4);
});

test("conversations are separate and can be deleted", async () => {
  await page.click("#new-chat-btn");
  await page.waitForSelector("text=Ask your documents");
  await ask("say: Second chat [1].");
  await answered();
  assert.equal(await page.locator("nav li").count(), 2);
  await page.goBack();
  await page.goBack();
  await page.waitForFunction(() => document.querySelectorAll("article").length === 4);

  for (let left = 1; left >= 0; left--) {
    await page.locator("nav li button").first().focus();
    await page.keyboard.press("Enter");
    await page.waitForFunction((n) => document.querySelectorAll("nav li").length === n, left);
  }
  await page.waitForSelector("text=Ask your documents");
});

test("leaving a chat stops its answer and nothing breaks", async () => {
  await ask(`slowly: ${"word ".repeat(200)}`);
  await lastAnswer().locator(".answer", { hasText: "word word" }).waitFor();
  await page.click("#new-chat-btn");
  await page.waitForSelector("text=Ask your documents");
  await page.waitForTimeout(500);
  await ask("say: Still works [1].");
  await answered();
  await lastAnswer().locator(".answer", { hasText: "Still works" }).waitFor();
});

test("the browser reported no error so far", () => assert.deepEqual(problems, []));

test("an expired session returns to sign-in", async () => {
  await context.clearCookies();
  await ask("say: anything");
  await page.waitForSelector("h1:has-text('Sign in')");
  await signIn("wrong password here");
  assert.equal(await page.locator("[role=alert]").innerText(), "The email or password is wrong.");
  await signIn(owner.password);
  await page.click("#log-out-btn");
  await page.waitForSelector("h1:has-text('Sign in')");
  await page.reload();
  await page.waitForSelector("h1:has-text('Sign in')");
});
