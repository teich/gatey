import { useEffect, useState } from "react";
import { apiFetch } from "../api/client";
import type { ShortcutConnectionView } from "../api/generated/ShortcutConnectionView";
import type { ShortcutCreatedResponse } from "../api/generated/ShortcutCreatedResponse";
import type { ShortcutStatusResponse } from "../api/generated/ShortcutStatusResponse";
import { useAuth } from "../auth/AuthContext";
import { formatDateTime } from "../lib/datetime";
import { BackLink, Note, PillButton, TextAction } from "../ui/kit";

export function ShortcutsPage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const [connection, setConnection] = useState<ShortcutConnectionView | null>(null);
  const [created, setCreated] = useState<ShortcutCreatedResponse | null>(null);
  const [pending, setPending] = useState(false);
  const [copied, setCopied] = useState<"" | "url" | "header">("");
  const [error, setError] = useState("");

  useEffect(() => {
    void apiFetch<ShortcutStatusResponse>("/api/shortcuts")
      .then((res) => setConnection(res.connection))
      .catch((err) => setError(err instanceof Error ? err.message : "Could not load shortcut status."));
  }, []);

  async function createKey() {
    setPending(true);
    setError("");
    try {
      const res = await apiFetch<ShortcutCreatedResponse>("/api/shortcuts", { method: "POST" });
      setCreated(res);
      setConnection(res.connection);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not create the key.");
    } finally {
      setPending(false);
    }
  }

  async function disconnect() {
    setPending(true);
    setError("");
    try {
      await apiFetch("/api/shortcuts", { method: "DELETE" });
      setCreated(null);
      setConnection(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not disconnect.");
    } finally {
      setPending(false);
    }
  }

  async function copy(kind: "url" | "header", text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(kind);
      window.setTimeout(() => setCopied(""), 2000);
    } catch {
      setError("Could not copy. Select the text and copy it by hand.");
    }
  }

  return (
    <>
      <BackLink to="/settings">Settings</BackLink>
      <div className="flex flex-col gap-2 px-6 pt-3.5">
        <h1 className="font-display text-[30px] leading-[38px] tracking-[-0.02em]">
          Open on
          <br />
          arrival
        </h1>
        <Note>An iPhone Shortcut opens the gate when you get home. Your location stays on your phone.</Note>
        {error ? <Note tone="danger">{error}</Note> : null}
      </div>

      <section className="mx-6 mt-6 flex flex-col gap-3 border-t border-line pt-4">
        <h2 className="text-[17px] font-semibold">Access key</h2>
        <Note>
          {connection
            ? `Active since ${formatDateTime(connection.createdAt, { month: "short", day: "numeric", year: "numeric" }, tz)}. A new key replaces it.`
            : "None yet. The Shortcut uses a key instead of your password."}
        </Note>
        <PillButton size="md" disabled={pending} onClick={() => void createKey()}>
          {pending ? "Working…" : connection ? "Replace key" : "Create key"}
        </PillButton>
      </section>

      {created ? (
        <section className="mx-6 mt-6 flex flex-col gap-4 border-t border-line pt-4">
          <Note>Shown once. Paste both into the Shortcut.</Note>
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between">
              <h2 className="text-[17px] font-semibold">URL</h2>
              <TextAction onClick={() => void copy("url", created.openUrl)}>{copied === "url" ? "Copied" : "Copy"}</TextAction>
            </div>
            <code className="rounded-[10px] border border-field-line bg-field px-4 py-3 text-[14px] break-all">{created.openUrl}</code>
          </div>
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between">
              <h2 className="text-[17px] font-semibold">Authorization header</h2>
              <TextAction onClick={() => void copy("header", `Bearer ${created.token}`)}>
                {copied === "header" ? "Copied" : "Copy"}
              </TextAction>
            </div>
            <code className="rounded-[10px] border border-field-line bg-field px-4 py-3 text-[14px] break-all">
              Bearer {created.token}
            </code>
          </div>
        </section>
      ) : null}

      {connection ? (
        <section className="mx-6 mt-6 flex flex-col items-start border-t border-line pt-2 pb-8">
          <TextAction disabled={pending} onClick={() => void disconnect()} className="!text-danger">
            Disconnect the Shortcut
          </TextAction>
        </section>
      ) : null}
    </>
  );
}
