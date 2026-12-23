"use client";

import { useEffect, useState, useCallback } from "react";
import {
  FileText, Trash2, RefreshCw, RotateCcw, Database, ExternalLink, FileCheck2, Loader2
} from "lucide-react";
import { fetchDocuments, deleteDocument, retryDocument, Document } from "@/lib/api";

/** What went wrong and what to do about it, by the server's error code. */
const FAILURES: Record<string, string> = {
  password_protected: "This PDF needs a password. Remove it and upload the file again.",
  no_text_found: "No text found. Scanned pages need text recognition (OCR) first.",
  unreadable_file: "The file is damaged or not a valid PDF.",
  extraction_timed_out: "Reading this file took too long.",
  too_much_text: "This file holds too much text.",
  too_large: "The page is larger than 50 MB.",
  model_unavailable: "The model server could not be reached. Start it, then retry.",
  model_rejected: "The model server refused. Check that the embedding model is installed.",
  url_blocked: "This address is on a private network and is blocked.",
  url_not_found: "The page was not found.",
  url_unreachable: "The site could not be reached.",
  unsupported_type: "Only PDFs, web pages and plain text are supported.",
};

interface DocumentManagerProps {
  refreshTrigger: number;
  onReadyChange: (ready: number) => void;
}

export default function DocumentManager({ refreshTrigger, onReadyChange }: DocumentManagerProps) {
  const [documents, setDocuments] = useState<Document[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const docs = await fetchDocuments();
      setDocuments(docs);
      setError(null);
      onReadyChange(docs.filter((d) => d.status === "ready").length);
    } catch (err) {
      setError((err as Error).message);
    }
  }, [onReadyChange]);

  const loadDocuments = useCallback(async () => {
    setIsLoading(true);
    await refresh();
    setIsLoading(false);
  }, [refresh]);

  // Poll while the worker still has something to do.
  const isWorking = documents.some((d) => d.status === "pending" || d.status === "processing");
  useEffect(() => {
    if (!isWorking) return;
    const intervalId = setInterval(refresh, 2000);
    return () => clearInterval(intervalId);
  }, [isWorking, refresh]);

  useEffect(() => {
    // Fetching on mount is the point of this effect.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    loadDocuments();
  }, [loadDocuments, refreshTrigger]);

  const change = async (id: string, action: (id: string) => Promise<void>) => {
    setBusyId(id);
    try {
      await action(id);
      await refresh();
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="glass-card p-5 flex flex-col gap-4 animate-in">
      {/* Header */}
      <div className="flex items-center justify-between">
        <h2 className="text-sm font-semibold text-[var(--text-primary)] flex items-center gap-2 tracking-wide uppercase">
          <Database size={14} className="text-[var(--accent-primary)]" />
          KNOWLEDGE BASE
        </h2>
        <div className="flex items-center gap-2">
          {documents.length > 0 && (
            <span className="badge badge-info py-0.5 px-2 bg-[rgba(129,140,248,0.15)] border-none">
              {documents.length}
            </span>
          )}
          <button
            id="refresh-docs-btn"
            className="btn-ghost p-1.5 rounded-md text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[rgba(255,255,255,0.05)]"
            onClick={loadDocuments}
            disabled={isLoading}
            title="Refresh"
          >
            <RefreshCw size={14} className={isLoading ? "animate-spin" : ""} />
          </button>
        </div>
      </div>

      {error && (
        <p role="alert" className="text-xs text-[var(--error)]">{error}</p>
      )}

      {/* Document List */}
      {documents.length === 0 ? (
        <div className="flex flex-col items-center justify-center py-8 px-4 text-center border border-dashed border-[var(--border-subtle)] rounded-xl bg-[rgba(255,255,255,0.01)]">
          <div className="w-12 h-12 rounded-full bg-[rgba(255,255,255,0.03)] flex items-center justify-center mb-3">
            <FileText size={20} className="text-[var(--text-muted)]" />
          </div>
          <p className="text-sm font-medium text-[var(--text-primary)] mb-1">No Sources Yet</p>
          <p className="text-xs text-[var(--text-muted)]">Upload a document to build your knowledge base.</p>
        </div>
      ) : (
        <ul className="space-y-2.5 max-h-72 overflow-y-auto pr-1 pb-1">
          {documents.map((doc) => (
            <li
              key={doc.id}
              className="flex items-start gap-3 p-3.5 rounded-xl bg-[rgba(255,255,255,0.02)] border border-[var(--border-subtle)] hover:border-[var(--border-medium)] hover:bg-[rgba(255,255,255,0.04)] transition-all group shadow-sm hover:shadow-md relative overflow-hidden"
            >
              <div className="absolute left-0 top-0 bottom-0 w-1 bg-[var(--accent-gradient)] opacity-0 group-hover:opacity-100 transition-opacity" />
              
              {/* Icon */}
              <div className="w-9 h-9 rounded-lg bg-[rgba(129,140,248,0.1)] flex items-center justify-center flex-shrink-0 mt-0.5 border border-[rgba(129,140,248,0.15)]">
                {doc.source_url ? (
                  <ExternalLink size={16} className="text-[var(--accent-primary)]" />
                ) : (
                  <FileCheck2 size={16} className="text-[var(--accent-primary)]" />
                )}
              </div>

              {/* Info */}
              <div className="flex-1 min-w-0 flex flex-col justify-center">
                <p
                  className="text-[13px] font-medium text-[var(--text-primary)] truncate"
                  title={doc.name}
                >
                  {doc.name}
                </p>
                <div className="flex items-center gap-2 mt-1">
                  {doc.status === "pending" || doc.status === "processing" ? (
                    <span className="text-[11px] font-medium text-[var(--accent-primary)] bg-[rgba(46,91,255,0.1)] px-1.5 py-0.5 rounded tracking-wider flex items-center gap-1">
                      <Loader2 size={10} className="animate-spin" />
                      {doc.status === "pending" ? "WAITING" : "PROCESSING"}
                    </span>
                  ) : doc.status === "failed" ? (
                    <button
                      className="text-[11px] font-medium text-[var(--error)] bg-[rgba(255,180,171,0.1)] px-1.5 py-0.5 rounded tracking-wider flex items-center gap-1"
                      onClick={() => change(doc.id, retryDocument)}
                      disabled={busyId === doc.id}
                    >
                      <RotateCcw size={10} /> FAILED, RETRY
                    </button>
                  ) : (
                    <span className="text-[11px] font-medium text-[var(--success)] bg-[rgba(52,211,153,0.1)] px-1.5 py-0.5 rounded uppercase tracking-wider">
                      {doc.page_count ? `${doc.page_count} ${doc.page_count === 1 ? "page" : "pages"}` : "Ready"}
                    </span>
                  )}
                </div>
                {doc.status === "failed" && (
                  <p className="text-[11px] mt-1 text-[var(--text-muted)]">
                    {FAILURES[doc.error_code ?? ""] ?? "Something went wrong on the server."}
                  </p>
                )}
              </div>

              {/* Delete */}
              <button
                id={`delete-doc-${doc.id}`}
                className="btn-danger opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-all p-2 rounded-lg mt-0.5 bg-[rgba(248,113,113,0.1)] border-transparent hover:border-[rgba(248,113,113,0.3)] hover:bg-[rgba(248,113,113,0.15)]"
                onClick={() => change(doc.id, deleteDocument)}
                disabled={busyId === doc.id}
                title="Delete document"
              >
                {busyId === doc.id ? (
                  <div className="spinner w-3.5 h-3.5 border-t-[var(--error)]" />
                ) : (
                  <Trash2 size={14} className="text-[var(--error)]" />
                )}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
