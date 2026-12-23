"use client";

import { useEffect, useState, useCallback } from "react";
import { Brain, CheckCircle2, Cloud, HardDrive, XCircle } from "lucide-react";
import { fetchStatus, Status } from "@/lib/api";

export default function StatusBar() {
  const [status, setStatus] = useState<Status | null>(null);
  const [error, setError] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const data = await fetchStatus();
      setStatus(data);
      setError(false);
    } catch {
      setError(true);
    }
  }, []);

  useEffect(() => {
    // Fetching on mount is the point of this effect.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    refresh();
    const interval = setInterval(refresh, 30_000);
    return () => clearInterval(interval);
  }, [refresh]);

  const connected = !error && status?.reachable;

  return (
    <div className="flex items-center gap-3 text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
      <div className="flex items-center gap-1.5">
        {connected ? (
          <CheckCircle2 size={11} style={{ color: "var(--success)" }} />
        ) : (
          <XCircle size={11} style={{ color: "var(--error)" }} />
        )}
        {connected ? "Model ready" : error ? "Server not reachable" : status ? "Model not reachable" : "Checking"}
      </div>
      {status && (
        <>
          <div className="flex items-center gap-1.5" title={status.model}>
            <Brain size={12} style={{ color: "var(--accent-primary)" }} />
            <span className="truncate max-w-[160px]">{status.model}</span>
          </div>
          {/* Privacy depends on this, so it is always visible. */}
          <div
            className="flex items-center gap-1.5"
            style={{ color: status.local ? "var(--text-muted)" : "var(--warning)" }}
            title={
              status.local
                ? "Questions and documents stay on your network."
                : "Questions and excerpts of your documents are sent to this model's provider."
            }
          >
            {status.local ? <HardDrive size={12} /> : <Cloud size={12} />}
            {status.local ? "Local" : "Hosted: excerpts leave your network"}
          </div>
        </>
      )}
    </div>
  );
}
