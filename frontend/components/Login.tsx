"use client";

import { useState } from "react";
import { AlertCircle, Brain } from "lucide-react";
import { enter } from "@/lib/api";

/** `setup` creates the owner account on a new server. */
export default function Login({ setup, onEnter }: { setup: boolean; onEnter: () => void }) {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [isLoading, setIsLoading] = useState(false);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setIsLoading(true);
    setError(null);
    try {
      await enter(setup ? "setup" : "login", email, password);
      onEnter();
    } catch (err) {
      setError((err as Error).message);
      setIsLoading(false);
    }
  };

  return (
    <main className="flex h-screen items-center justify-center px-4" style={{ background: "var(--bg-primary)" }}>
      <form onSubmit={handleSubmit} className="glass-card w-full max-w-sm p-6 flex flex-col gap-4">
        <div className="flex items-center gap-3">
          <Brain size={20} style={{ color: "var(--accent-primary)" }} />
          <h1 className="text-lg font-bold" style={{ color: "var(--text-primary)" }}>
            {setup ? "Create the owner account" : "Sign in"}
          </h1>
        </div>
        {setup && (
          <p className="text-[13px]" style={{ color: "var(--text-secondary)" }}>
            This server is new. The account you create now owns it, and sign-up closes afterwards.
          </p>
        )}
        <label className="flex flex-col gap-1 text-[13px]" style={{ color: "var(--text-secondary)" }}>
          Email
          <input
            id="login-email"
            type="email"
            required
            autoFocus
            autoComplete="username"
            className="sidebar-input"
            value={email}
            onChange={(e) => setEmail(e.target.value)}
          />
        </label>
        <label className="flex flex-col gap-1 text-[13px]" style={{ color: "var(--text-secondary)" }}>
          {setup ? "Password (at least 12 characters)" : "Password"}
          <input
            id="login-password"
            type="password"
            required
            minLength={setup ? 12 : undefined}
            autoComplete={setup ? "new-password" : "current-password"}
            className="sidebar-input"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </label>
        {error && (
          <p role="alert" className="flex items-start gap-2 text-[13px]" style={{ color: "var(--error)" }}>
            <AlertCircle size={14} className="flex-shrink-0 mt-0.5" /> {error}
          </p>
        )}
        <button type="submit" className="btn-primary justify-center py-2" disabled={isLoading}>
          {setup ? "Create account" : "Sign in"}
        </button>
      </form>
    </main>
  );
}
