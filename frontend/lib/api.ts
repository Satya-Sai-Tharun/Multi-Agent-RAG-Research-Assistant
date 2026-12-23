/** All calls to the server. Paths are relative: next.config.js forwards /api to it. */

export interface Citation {
  /** The number in the answer, as in [2]. */
  marker: number;
  document_id: string;
  document_name: string;
  page: number | null;
  quote: string;
}

export interface Document {
  id: string;
  name: string;
  status: "pending" | "processing" | "ready" | "failed";
  page_count: number | null;
  error_code: string | null;
  source_url: string | null;
}

export type Verdict = "cited" | "uncited" | "not_found";

export interface Message {
  id: string;
  role: "user" | "assistant";
  content: string;
  status: "complete" | "cancelled" | "failed";
  verdict: Verdict | null;
  citations: Citation[];
}

export interface Conversation {
  id: string;
  title: string;
}

export interface Status {
  model: string;
  local: boolean;
  reachable: boolean;
}

export type StreamEvent =
  | { type: "started"; conversation_id: string }
  | { type: "stage"; name: "searching" | "answering" }
  | { type: "token"; text: string }
  | { type: "citations"; items: Citation[] }
  | { type: "done"; message_id: string; verdict: Verdict }
  | { type: "error"; code: string; message: string };

export const SIGNED_OUT = "rag-signed-out";

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number
  ) {
    super(message);
  }
}

async function request(path: string, init?: RequestInit): Promise<Response> {
  let res: Response;
  try {
    res = await fetch(`/api/${path}`, init);
  } catch (err) {
    if (init?.signal?.aborted) throw err;
    throw new ApiError("The server cannot be reached. Check your connection and try again.", 0);
  }
  if (!res.ok) {
    // The session ended: the page listens for this and shows the sign-in form.
    if (res.status === 401 && path !== "login") window.dispatchEvent(new Event(SIGNED_OUT));
    const problem: { title?: string } | null = await res.json().catch(() => null);
    throw new ApiError(problem?.title ?? "The server cannot be reached. Try again shortly.", res.status);
  }
  return res;
}

function post(path: string, body: unknown, signal?: AbortSignal): Promise<Response> {
  return request(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
    signal,
  });
}

export async function setupNeeded(): Promise<boolean> {
  return (await (await request("setup")).json()).needed;
}

/** Null if nobody is signed in. */
export async function currentUser(): Promise<{ email: string; role: string } | null> {
  try {
    return await (await request("me")).json();
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) return null;
    throw err;
  }
}

export async function enter(kind: "setup" | "login", email: string, password: string) {
  await post(kind, { email, password });
}

export async function logOut() {
  await post("logout", {});
}

export async function fetchStatus(): Promise<Status> {
  return (await request("status")).json();
}

export async function fetchDocuments(): Promise<Document[]> {
  return (await request("documents")).json();
}

export async function uploadPDF(file: File) {
  await request(`documents?name=${encodeURIComponent(file.name)}`, { method: "POST", body: file });
}

export async function uploadURL(url: string) {
  await post("documents/url", { url });
}

export async function retryDocument(id: string) {
  await post(`documents/${id}/retry`, {});
}

export async function deleteDocument(id: string) {
  await request(`documents/${id}`, { method: "DELETE" });
}

export async function fetchConversations(): Promise<Conversation[]> {
  return (await request("conversations")).json();
}

export async function fetchMessages(id: string): Promise<Message[]> {
  return (await (await request(`conversations/${id}`)).json()).messages;
}

export async function deleteConversation(id: string) {
  await request(`conversations/${id}`, { method: "DELETE" });
}

/**
 * Asks a question and reports each event. Throws if the answer fails or breaks off, so
 * a cut connection never looks like a finished answer.
 */
export async function ask(
  question: string,
  conversationId: string | null,
  signal: AbortSignal,
  onEvent: (event: StreamEvent) => void
) {
  const res = await post("ask", { question, conversation_id: conversationId }, signal);
  const reader = res.body!.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  while (true) {
    const { done, value } = await reader.read();
    if (done) throw new ApiError("The connection was lost before the answer was complete.", 0);
    buffer += value;
    const lines = buffer.split("\n");
    buffer = lines.pop() ?? "";
    for (const line of lines) {
      if (!line.startsWith("data:")) continue;
      const event: StreamEvent = JSON.parse(line.slice(5));
      if (event.type === "error") throw new ApiError(event.message, 0);
      onEvent(event);
      if (event.type === "done") return;
    }
  }
}
