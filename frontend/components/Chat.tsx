"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  Loader2, Bot, User, BookOpen, ChevronDown, ChevronUp, ArrowUp, Sparkles, Database, Square, AlertTriangle, ExternalLink
} from "lucide-react";
import { motion, AnimatePresence } from "framer-motion";
import { ask, fetchMessages, Citation, Message as SavedMessage } from "@/lib/api";

type Message = SavedMessage & {
  isStreaming?: boolean;
  stage?: "searching" | "answering";
  error?: string;
};

interface ChatInterfaceProps {
  /** Null for a new conversation, which the server creates with the first question. */
  conversationId: string | null;
  hasDocuments: boolean;
  onStarted: (id: string) => void;
}

export default function ChatInterface({ conversationId, hasDocuments, onStarted }: ChatInterfaceProps) {
  const [messages, setMessages] = useState<Message[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [input, setInput] = useState("");
  const [isLoading, setIsLoading] = useState(false);
  const [expandedCitations, setExpandedCitations] = useState<Set<string>>(new Set());
  const bottomRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const conversation = useRef(conversationId);
  const running = useRef<AbortController | null>(null);

  // The page gives this component a new key for each conversation, so this runs once.
  useEffect(() => {
    if (conversation.current) {
      fetchMessages(conversation.current)
        .then(setMessages)
        .catch((err: Error) => setLoadError(err.message));
    }
    return () => running.current?.abort();
  }, []);

  const scrollToBottom = () =>
    bottomRef.current?.scrollIntoView({ behavior: "smooth" });

  useEffect(() => { scrollToBottom(); }, [messages]);

  // Auto-resize textarea
  useEffect(() => {
    const ta = textareaRef.current;
    if (ta) {
      ta.style.height = "auto";
      ta.style.height = Math.min(ta.scrollHeight, 200) + "px";
    }
  }, [input]);

  const toggleCitations = (msgId: string) => {
    setExpandedCitations((prev) => {
      const next = new Set(prev);
      if (!next.delete(msgId)) next.add(msgId);
      return next;
    });
  };

  const handleSubmit = useCallback(async () => {
    const question = input.trim();
    if (!question || isLoading) return;

    const blank = { status: "complete" as const, verdict: null, citations: [] };
    const answerId = crypto.randomUUID();
    const update = (change: (message: Message) => Partial<Message>) =>
      setMessages((all) => all.map((m) => (m.id === answerId ? { ...m, ...change(m) } : m)));
    setMessages((all) => [
      ...all,
      { ...blank, id: crypto.randomUUID(), role: "user", content: question },
      { ...blank, id: answerId, role: "assistant", content: "", isStreaming: true },
    ]);
    setInput("");
    setIsLoading(true);

    const controller = new AbortController();
    running.current = controller;
    try {
      await ask(question, conversation.current, controller.signal, (event) => {
        if (event.type === "started") {
          if (!conversation.current) onStarted(event.conversation_id);
          conversation.current = event.conversation_id;
        } else if (event.type === "stage") update(() => ({ stage: event.name }));
        else if (event.type === "token") update((m) => ({ content: m.content + event.text }));
        else if (event.type === "citations") update(() => ({ citations: event.items }));
        else if (event.type === "done") update(() => ({ verdict: event.verdict }));
      });
    } catch (err) {
      if (controller.signal.aborted) update(() => ({ status: "cancelled" }));
      else update(() => ({ status: "failed", error: (err as Error).message }));
    } finally {
      update(() => ({ isStreaming: false }));
      setIsLoading(false);
    }
  }, [input, isLoading, onStarted]);

  const isEmpty = messages.length === 0;

  return (
    <div className="flex flex-col h-full relative">
      {/* Message Area */}
      <div className="flex-1 overflow-y-auto px-4 sm:px-10 pt-8 pb-4">
        {loadError ? (
          <p role="alert" className="text-center" style={{ color: "var(--error)" }}>{loadError}</p>
        ) : isEmpty && conversationId ? (
          <Loader2 className="animate-spin mx-auto" aria-label="Loading" />
        ) : isEmpty ? (
          <EmptyState hasDocuments={hasDocuments} setInput={setInput} />
        ) : (
          <div className="space-y-8 max-w-5xl mx-auto">
            <AnimatePresence initial={false}>
              {messages.map((msg) => (
                <motion.div
                  key={msg.id}
                  initial={{ opacity: 0, y: 15 }}
                  animate={{ opacity: 1, y: 0 }}
                  transition={{ duration: 0.3 }}
                >
                  <MessageBubble
                    message={msg}
                    showCitations={expandedCitations.has(msg.id)}
                    onToggleCitations={() => toggleCitations(msg.id)}
                  />
                </motion.div>
              ))}
              </AnimatePresence>
            <div ref={bottomRef} className="h-4" />
          </div>
        )}
      </div>

      {/* Input Area */}
      <div
        className="w-full px-4 sm:px-10 pb-6 pt-2 relative flex-shrink-0"
        style={{ background: "var(--bg-primary)" }}
      >
        <div 
          className="absolute top-[-40px] left-0 right-0 h-[40px] pointer-events-none"
          style={{ background: "linear-gradient(to top, var(--bg-primary) 0%, transparent 100%)" }}
        />
        <div className="max-w-5xl mx-auto">
          <div className="floating-input flex items-end gap-2 px-4 py-3">
            <textarea
              id="chat-input"
              ref={textareaRef}
              rows={1}
              className="input-field flex-1 py-1 px-0"
              placeholder={
                hasDocuments
                  ? "Ask anything about your documents..."
                  : "Upload a document first to start querying..."
              }
              value={input}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  handleSubmit();
                }
              }}
              disabled={isLoading || !hasDocuments}
            />
            <button
              id="chat-send-btn"
              className={`w-9 h-9 rounded-full flex items-center justify-center flex-shrink-0 transition-all ${
                isLoading || (input.trim() && hasDocuments)
                  ? "text-white"
                  : "opacity-40"
              }`}
              style={{
                background:
                  isLoading || (input.trim() && hasDocuments)
                    ? "var(--accent-gradient)"
                    : "var(--bg-card-high)",
                transform:
                  isLoading || (input.trim() && hasDocuments)
                    ? "scale(1)"
                    : "scale(0.9)",
              }}
              onClick={isLoading ? () => running.current?.abort() : handleSubmit}
              disabled={!isLoading && (!input.trim() || !hasDocuments)}
              aria-label={isLoading ? "Stop" : "Send"}
            >
              {isLoading ? (
                <Square size={13} fill="currentColor" />
              ) : (
                <ArrowUp size={17} strokeWidth={2.5} />
              )}
            </button>
          </div>
          <p
            className="text-center mt-2 text-[11px] tracking-wide"
            style={{ color: "var(--text-muted)" }}
          >
            AI can make mistakes — verify important information from citations.
          </p>
        </div>
      </div>
    </div>
  );
}

// ─── Message Bubble ────────────────────────────────────────────────────────────

function MessageBubble({
  message,
  showCitations,
  onToggleCitations,
}: {
  message: Message;
  showCitations: boolean;
  onToggleCitations: () => void;
}) {
  const isUser = message.role === "user";

  return (
    <div className={`flex gap-4 ${isUser ? "flex-row-reverse" : "flex-row"}`}>
      {/* Avatar */}
      <div
        className="w-9 h-9 rounded flex-shrink-0 flex items-center justify-center"
        style={{
          background: isUser ? "var(--bg-card-high)" : "var(--accent-gradient)",
          border: `1px solid ${isUser ? "var(--border-medium)" : "transparent"}`,
          borderRadius: "var(--radius-xs)",
        }}
      >
        {isUser ? (
          <User size={16} style={{ color: "var(--text-secondary)" }} />
        ) : (
          <Bot size={18} className="text-white" strokeWidth={2} />
        )}
      </div>

      {/* Content */}
      <div className={`flex-1 flex flex-col gap-2 max-w-[95%] ${isUser ? "items-end" : "items-start"}`}>
        {!isUser && message.isStreaming && message.stage && (
          <div className="flex items-center gap-1.5 mb-2 text-xs font-medium text-[var(--accent-primary)]">
            {message.stage === "searching" ? <Database size={12} /> : <Bot size={12} />}
            {message.stage === "searching" ? "Searching your documents" : "Writing the answer"}
          </div>
        )}

        {/* Bubble */}
        <div
          className={`rounded px-5 py-4 w-full`}
          style={{
            borderRadius: "var(--radius-sm)",
            background: isUser ? "var(--bg-card-high)" : "transparent",
            border: isUser ? `1px solid var(--border-medium)` : "none",
            padding: isUser ? undefined : "0",
          }}
        >
          {message.content ? (
            <div
              className={`text-[15px] leading-relaxed whitespace-pre-wrap ${message.isStreaming ? "cursor-blink" : ""}`}
              style={{ color: "var(--text-primary)" }}
            >
              {message.content}
            </div>
          ) : message.isStreaming && (
            <div className="flex items-center gap-3 py-2" style={{ color: "var(--text-secondary)" }}>
              <div className="flex gap-1">
                {[0, 150, 300].map((delay) => (
                  <div
                    key={delay}
                    className="w-2 h-2 rounded-full animate-bounce"
                    style={{ background: "var(--accent-blue)", animationDelay: `${delay}ms` }}
                  />
                ))}
              </div>
            </div>
          )}
        </div>

        {!isUser && <Notice message={message} />}

        {/* Citations */}
        {!isUser && message.citations.length > 0 && (
          <div className="w-full mt-1">
            <button
              className="flex items-center gap-1.5 text-[12px] font-medium px-3 py-1.5 rounded transition-all"
              style={{
                color: "var(--text-muted)",
                background: "var(--bg-card)",
                border: `1px solid var(--border-subtle)`,
                borderRadius: "var(--radius-xs)",
              }}
              onMouseEnter={(e) => {
                (e.currentTarget as HTMLButtonElement).style.color = "var(--accent-primary)";
                (e.currentTarget as HTMLButtonElement).style.borderColor = "var(--border-accent)";
              }}
              onMouseLeave={(e) => {
                (e.currentTarget as HTMLButtonElement).style.color = "var(--text-muted)";
                (e.currentTarget as HTMLButtonElement).style.borderColor = "var(--border-subtle)";
              }}
              onClick={onToggleCitations}
            >
              <BookOpen size={12} />
              {message.citations.length} Source{message.citations.length > 1 ? "s" : ""}
              {showCitations ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
            </button>

            {showCitations && (
              <div className="mt-2 grid grid-cols-1 sm:grid-cols-2 gap-2 animate-in">
                {message.citations.map((c) => (
                  <div key={c.marker} className="citation-card flex-col !items-start">
                    <CitationLink citation={c} />
                    <p className="text-[12px] whitespace-pre-wrap max-h-40 overflow-y-auto" style={{ color: "var(--text-secondary)" }}>
                      {c.quote}
                    </p>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

/** Says so when an answer is incomplete or has no source. Never by colour alone. */
function Notice({ message }: { message: Message }) {
  const text =
    message.status === "failed"
      ? message.error ?? "This answer failed. Ask again."
      : message.status === "cancelled"
        ? "Stopped. This answer is incomplete."
        : message.verdict === "uncited"
          ? "This answer names no source in your documents. Do not rely on it."
          : null;
  if (!text) return null;
  return (
    <p role="status" className="flex items-center gap-1.5 text-[13px]" style={{ color: "var(--warning)" }}>
      <AlertTriangle size={13} className="flex-shrink-0" /> {text}
    </p>
  );
}

function CitationLink({ citation }: { citation: Citation }) {
  const label = `[${citation.marker}] ${citation.document_name}${citation.page ? `, page ${citation.page}` : ""}`;
  // Only PDFs have pages. For a web page the quote below is what was read.
  if (!citation.page) return <p className="source-name text-[13px]">{label}</p>;
  return (
    <a
      className="source-name text-[13px] flex items-center gap-1.5 underline"
      href={`/api/documents/${citation.document_id}/file#page=${citation.page}`}
      target="_blank"
      rel="noreferrer"
    >
      {label} <ExternalLink size={12} className="flex-shrink-0" />
    </a>
  );
}

// ─── Empty State ───────────────────────────────────────────────────────────────

function EmptyState({
  hasDocuments,
  setInput,
}: {
  hasDocuments: boolean;
  setInput: (s: string) => void;
}) {
  const suggestions = [
    "What are the main findings of this document?",
    "Summarize the methodology used.",
    "What conclusions does the author draw?",
    "Identify the key risk factors discussed.",
  ];

  return (
    <div className="flex flex-col items-center justify-center h-full min-h-[500px] gap-8 text-center px-4 animate-in">
      {/* Icon */}
      <div
        className="w-16 h-16 flex items-center justify-center relative overflow-hidden"
        style={{
          background: "var(--bg-card-high)",
          border: `1px solid var(--border-medium)`,
          borderRadius: "var(--radius-md)",
        }}
      >
        <div
          className="absolute inset-0 opacity-20"
          style={{ background: "var(--accent-gradient)" }}
        />
        <Sparkles size={28} style={{ color: "var(--accent-primary)" }} />
      </div>

      <div className="max-w-md">
        <h3
          className="text-2xl font-bold mb-3 tracking-tight"
          style={{ color: "var(--text-primary)" }}
        >
          {hasDocuments ? "How can I help you today?" : "Welcome to RAG Research"}
        </h3>
        <p className="text-[15px] leading-relaxed" style={{ color: "var(--text-secondary)" }}>
          {hasDocuments
            ? "Ask questions about your documents. Every answer names the pages it came from."
            : "Upload a PDF or provide a web link in the sidebar to start building your knowledge base."}
        </p>
      </div>

      {hasDocuments && (
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 max-w-xl w-full">
          {suggestions.map((s, i) => (
            <button
              key={i}
              onClick={() => setInput(s)}
              className="text-left px-4 py-3.5 flex items-start gap-3 group transition-all"
              style={{
                background: "var(--bg-card)",
                border: `1px solid var(--border-subtle)`,
                borderRadius: "var(--radius-xs)",
              }}
              onMouseEnter={(e) => {
                (e.currentTarget as HTMLButtonElement).style.borderColor = "var(--border-accent)";
                (e.currentTarget as HTMLButtonElement).style.background = "var(--bg-card-high)";
              }}
              onMouseLeave={(e) => {
                (e.currentTarget as HTMLButtonElement).style.borderColor = "var(--border-subtle)";
                (e.currentTarget as HTMLButtonElement).style.background = "var(--bg-card)";
              }}
            >
              <div
                className="w-5 h-5 rounded-full flex items-center justify-center flex-shrink-0 mt-0.5"
                style={{ background: "rgba(46,91,255,0.15)" }}
              >
                <ArrowUp size={11} style={{ color: "var(--accent-primary)" }} />
              </div>
              <span className="text-[13px] font-medium" style={{ color: "var(--text-secondary)" }}>
                {s}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
