import { useEffect, useState, type FormEvent } from "react";
import { useNavigate } from "react-router-dom";
import { apiFetch } from "../api/client";
import type { PublicConfigResponse } from "../api/generated/PublicConfigResponse";
import { useAuth } from "../auth/AuthContext";
import { BottomBar, Field, Note, PillButton, Screen, Wordmark, useShellChrome } from "../ui/kit";

export function SignInPage() {
  useShellChrome();
  const { me, refresh } = useAuth();
  const navigate = useNavigate();
  const [siteName, setSiteName] = useState("");
  const [identifier, setIdentifier] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);

  useEffect(() => {
    void apiFetch<PublicConfigResponse>("/api/config")
      .then((c) => {
        setSiteName(c.siteName);
        document.title = c.siteName;
      })
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    if (me) navigate("/", { replace: true });
  }, [me, navigate]);

  async function onSubmit(e: FormEvent) {
    e.preventDefault();
    setError("");
    setPending(true);
    try {
      await apiFetch("/api/auth/sign-in", {
        method: "POST",
        body: JSON.stringify({ identifier, password }),
      });
      await refresh();
      navigate("/", { replace: true });
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not sign in.");
    } finally {
      setPending(false);
    }
  }

  return (
    <Screen>
      <form onSubmit={onSubmit} className="flex grow flex-col">
        <header className="flex h-11 items-center px-6">
          <Wordmark />
        </header>
        <div className="flex flex-col gap-2 px-6 pt-3.5">
          <h1 className="font-display text-[42px] leading-[48px] tracking-[-0.02em]">Sign in</h1>
          <p className="min-h-[22px] text-[15px] leading-[22px] text-muted">{siteName}</p>
        </div>
        <div className="flex flex-col gap-5 px-6 pt-6">
          <Field
            label="Username or email"
            type="text"
            autoComplete="username"
            autoCapitalize="none"
            autoCorrect="off"
            required
            value={identifier}
            onChange={(e) => setIdentifier(e.target.value)}
          />
          <Field
            label="Password"
            type="password"
            autoComplete="current-password"
            required
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
          {error ? <Note tone="danger">{error}</Note> : null}
        </div>
        <div aria-hidden="true" className="retro-grid mt-2.5 min-h-6 grow" />
        <BottomBar>
          <PillButton type="submit" disabled={pending}>
            {pending ? "Signing in…" : "Sign in"}
          </PillButton>
        </BottomBar>
      </form>
    </Screen>
  );
}
