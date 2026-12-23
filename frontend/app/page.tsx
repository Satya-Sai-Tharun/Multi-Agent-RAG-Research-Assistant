"use client";

import { useState, useEffect, useCallback } from "react";
import {
  Plus, MessageSquare, Trash2, Brain, ChevronRight, LogOut
} from "lucide-react";
import ChatInterface from "@/components/Chat";
import UploadWidget from "@/components/Upload";
import DocumentManager from "@/components/DocumentManager";
import Login from "@/components/Login";
import StatusBar from "@/components/StatusBar";
import {
  Conversation, currentUser, deleteConversation, fetchConversations, logOut, setupNeeded, SIGNED_OUT
} from "@/lib/api";

type Access = "checking" | "setup" | "login" | "in" | { error: string };

export default function HomePage() {
  const [access, setAccess] = useState<Access>("checking");

  const check = useCallback(async () => {
    try {
      if (await currentUser()) setAccess("in");
      else setAccess((await setupNeeded()) ? "setup" : "login");
    } catch (err) {
      setAccess({ error: (err as Error).message });
    }
  }, []);

  useEffect(() => {
    // Earlier versions kept every chat in the browser. They live on the server now.
    localStorage.removeItem("rag-app-storage");
    // Fetching on mount is the point of this effect.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    check();
    const onSignedOut = () => setAccess((current) => (current === "in" ? "login" : current));
    window.addEventListener(SIGNED_OUT, onSignedOut);
    return () => window.removeEventListener(SIGNED_OUT, onSignedOut);
  }, [check]);

  if (access === "in") return <Workspace onLeave={() => setAccess("login")} />;
  if (access === "setup" || access === "login") {
    return <Login setup={access === "setup"} onEnter={() => setAccess("in")} />;
  }
  return (
    <main className="flex h-screen flex-col items-center justify-center gap-4">
      {access === "checking" ? (
        <div className="spinner" aria-label="Loading" />
      ) : (
        <>
          <p role="alert" style={{ color: "var(--error)" }}>{access.error}</p>
          <button className="btn-secondary" onClick={check}>Try again</button>
        </>
      )}
    </main>
  );
}

function Workspace({ onLeave }: { onLeave: () => void }) {
  const [conversations, setConversations] = useState<Conversation[]>([]);
  // `key` stays the same when a new conversation gets its ID, so the answer keeps streaming.
  const [active, setActive] = useState<{ key: string; id: string | null }>({ key: "new", id: null });
  const [readyDocuments, setReadyDocuments] = useState(0);
  const [refreshTrigger, setRefreshTrigger] = useState(0);
  const [error, setError] = useState<string | null>(null);

  const loadConversations = useCallback(async () => {
    try {
      setConversations(await fetchConversations());
      setError(null);
    } catch (err) {
      setError((err as Error).message);
    }
  }, []);

  useEffect(() => {
    // Fetching on mount is the point of this effect.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    loadConversations();
  }, [loadConversations]);

  const handleNewChat = useCallback(() => setActive({ key: crypto.randomUUID(), id: null }), []);

  // Opening the open conversation again would remount it and cut off a running answer.
  const handleSelect = (id: string) =>
    setActive((current) => (current.id === id ? current : { key: id, id }));

  const handleStarted = useCallback(
    (id: string) => {
      setActive((current) => ({ ...current, id }));
      loadConversations();
    },
    [loadConversations]
  );

  const handleDelete = async (id: string, e: React.MouseEvent) => {
    e.stopPropagation();
    try {
      await deleteConversation(id);
      if (active.id === id) handleNewChat();
      await loadConversations();
    } catch (err) {
      setError((err as Error).message);
    }
  };

  const handleLogOut = async () => {
    try {
      await logOut();
      onLeave();
    } catch (err) {
      setError((err as Error).message);
    }
  };

  const handleUploadSuccess = useCallback(() => {
    setRefreshTrigger((t) => t + 1);
  }, []);

  return (
    <div className="flex h-screen overflow-hidden" style={{ background: "var(--bg-primary)" }}>
      {/* ─── Sidebar ──────────────────────────────────────────────────────── */}
      <aside className="sidebar overflow-y-auto flex-col">
        {/* Branding */}
        <div className="px-5 pt-6 pb-4">
          <div className="flex items-center gap-3 mb-1">
            <div
              className="w-8 h-8 rounded flex items-center justify-center flex-shrink-0"
              style={{ background: "var(--accent-gradient)" }}
            >
              <Brain size={16} className="text-white" />
            </div>
            <div>
              <h1 className="text-[13px] font-bold tracking-tight" style={{ color: "var(--text-primary)" }}>
                RAG Research
              </h1>
              <p className="text-[10px] font-medium tracking-widest uppercase" style={{ color: "var(--text-muted)" }}>
                Intelligence Layer
              </p>
            </div>
          </div>
        </div>

        <div className="divider mx-4" />

        {/* New Chat Button */}
        <div className="px-3 mb-3">
          <button
            id="new-chat-btn"
            onClick={handleNewChat}
            className="btn-primary w-full text-[13px] py-2.5 rounded"
            style={{ borderRadius: "var(--radius-xs)" }}
          >
            <Plus size={15} strokeWidth={2.5} />
            New Chat
          </button>
        </div>

        {/* Chat Sessions */}
        <div className="flex-1 px-2 mb-2">
          <p className="text-[10px] font-semibold tracking-widest uppercase px-2 mb-2" style={{ color: "var(--text-muted)" }}>
            Conversations
          </p>
          {conversations.length === 0 ? (
            <p className="text-[12px] px-2 py-4 text-center" style={{ color: "var(--text-muted)" }}>
              No conversations yet
            </p>
          ) : (
            <ul className="space-y-0.5">
              {conversations.map((session) => (
                <li key={session.id}>
                  <div
                    className={`session-item w-full text-left group ${active.id === session.id ? "active" : ""}`}
                    onClick={() => handleSelect(session.id)}
                    id={`session-${session.id}`}
                    role="button"
                    tabIndex={0}
                    onKeyDown={(e) => {
                      // Not when the key was pressed on the delete button inside.
                      if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
                        handleSelect(session.id);
                      }
                    }}
                  >
                    <MessageSquare
                      size={14}
                      className="flex-shrink-0"
                      style={{ color: active.id === session.id ? "var(--accent-blue)" : "var(--text-muted)" }}
                    />
                    <span
                      className="flex-1 text-[13px] truncate font-medium"
                      style={{ color: active.id === session.id ? "var(--text-primary)" : "var(--text-secondary)" }}
                    >
                      {session.title}
                    </span>
                    <button
                      className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-opacity p-1 rounded hover:bg-white/10"
                      onClick={(e) => handleDelete(session.id, e)}
                      title="Delete conversation"
                      aria-label={`Delete conversation ${session.title}`}
                    >
                      <Trash2 size={12} style={{ color: "var(--text-muted)" }} />
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="divider mx-4" />

        {/* Knowledge Base */}
        <div className="px-3 pb-2 space-y-3">
          <UploadWidget onSuccess={handleUploadSuccess} />
          <DocumentManager
            refreshTrigger={refreshTrigger}
            onReadyChange={setReadyDocuments}
          />
        </div>

        {/* Footer */}
        <div
          className="px-4 py-3 mt-auto border-t"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          {error && <p role="alert" className="text-[11px] mb-2" style={{ color: "var(--error)" }}>{error}</p>}
          <button
            id="log-out-btn"
            className="flex items-center gap-2 text-[11px]"
            style={{ color: "var(--text-muted)" }}
            onClick={handleLogOut}
          >
            <LogOut size={11} /> Sign out
          </button>
        </div>
      </aside>

      {/* ─── Main Chat Area ───────────────────────────────────────────────── */}
      <main className="flex-1 flex flex-col overflow-hidden" style={{ background: "var(--bg-primary)" }}>
        {/* Top Bar */}
        <header
          className="flex items-center justify-between px-6 py-3 flex-shrink-0"
          style={{ borderBottom: `1px solid var(--border-subtle)` }}
        >
          <div className="flex items-center gap-2">
            <ChevronRight size={14} style={{ color: "var(--text-muted)" }} />
            <span className="text-[13px] font-medium" style={{ color: "var(--text-secondary)" }}>
              {conversations.find((c) => c.id === active.id)?.title ?? "Research Chat"}
            </span>
          </div>
          <StatusBar />
        </header>

        {/* Chat */}
        <div className="flex-1 overflow-hidden">
          <ChatInterface
            key={active.key}
            conversationId={active.id}
            hasDocuments={readyDocuments > 0}
            onStarted={handleStarted}
          />
        </div>
      </main>
    </div>
  );
}
