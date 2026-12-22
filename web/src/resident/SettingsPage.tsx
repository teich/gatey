import { useCallback, useState, type FormEvent, type ReactNode } from "react";
import { Link, useNavigate } from "react-router-dom";
import { ChevronRight } from "lucide-react";
import { apiFetch } from "../api/client";
import { useAuth } from "../auth/AuthContext";
import { formatPhoneNumber } from "../lib/datetime";
import { BackLink, Field, Note, PillButton, Sheet } from "../ui/kit";

const rowClass = "flex h-[58px] w-full items-center justify-between border-t border-line text-left text-[17px] font-medium";

function RowValue({ children }: { children?: ReactNode }) {
  return (
    <span className="flex items-center gap-2 font-normal text-muted">
      {children}
      <ChevronRight aria-hidden="true" className="size-[18px] text-action" />
    </span>
  );
}

export function SettingsPage() {
  const { me, signOut } = useAuth();
  const navigate = useNavigate();
  const [pwOpen, setPwOpen] = useState(false);
  const [currentPassword, setCurrentPassword] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [pwError, setPwError] = useState("");
  const [pwDone, setPwDone] = useState(false);
  const [pwPending, setPwPending] = useState(false);
  const closePassword = useCallback(() => setPwOpen(false), []);

  async function submitPassword(e: FormEvent) {
    e.preventDefault();
    setPwError("");
    if (newPassword.length < 8) {
      setPwError("New password needs at least 8 characters.");
      return;
    }
    if (newPassword !== confirm) {
      setPwError("Passwords do not match.");
      return;
    }
    setPwPending(true);
    try {
      await apiFetch("/api/auth/change-password", {
        method: "POST",
        body: JSON.stringify({ currentPassword, newPassword }),
      });
      setPwDone(true);
      setCurrentPassword("");
      setNewPassword("");
      setConfirm("");
    } catch (err) {
      setPwError(err instanceof Error ? err.message : "Could not change password.");
    } finally {
      setPwPending(false);
    }
  }

  return (
    <>
      <BackLink to="/">Gate</BackLink>
      <h1 className="px-6 pt-3.5 font-display text-[30px] leading-[38px] tracking-[-0.02em]">Settings</h1>

      <div className="flex flex-col gap-0.5 px-6 pt-6 pb-5">
        <p className="text-[17px] font-semibold">{me?.user.name}</p>
        <Note>
          {me?.user.householdName} · @{me?.user.username}
        </Note>
      </div>

      <div className="mx-6 flex flex-col border-b border-line">
        <Link to="/shortcuts" className={rowClass}>
          <span>Open on arrival</span>
          <RowValue>iPhone Shortcut</RowValue>
        </Link>
        {me?.gatePhoneNumber ? (
          <a href={`tel:${me.gatePhoneNumber}`} className={rowClass}>
            <span>Call to open</span>
            <RowValue>{formatPhoneNumber(me.gatePhoneNumber)}</RowValue>
          </a>
        ) : null}
        <button
          type="button"
          onClick={() => {
            setPwDone(false);
            setPwError("");
            setPwOpen(true);
          }}
          className={rowClass}
        >
          <span>Change password</span>
          <RowValue />
        </button>
        {me?.user.isAdmin ? (
          <Link to="/admin" className={rowClass}>
            <span>Administration</span>
            <RowValue />
          </Link>
        ) : null}
        <button
          type="button"
          onClick={async () => {
            await signOut();
            navigate("/sign-in", { replace: true });
          }}
          className={`${rowClass} text-danger`}
        >
          Sign out
        </button>
      </div>

      <div className="px-6 pt-4">
        <Note>{me?.siteName}</Note>
      </div>

      {pwOpen ? (
        <Sheet title="Change password" onClose={closePassword}>
          {pwDone ? (
            <>
              <p className="text-[17px] font-medium">Password changed. Other devices were signed out.</p>
              <PillButton size="md" onClick={closePassword}>
                Done
              </PillButton>
            </>
          ) : (
            <form onSubmit={submitPassword} className="flex flex-col gap-5">
              <Field
                label="Current password"
                type="password"
                autoComplete="current-password"
                required
                value={currentPassword}
                onChange={(e) => setCurrentPassword(e.target.value)}
              />
              <Field
                label="New password"
                hint="8 or more characters"
                type="password"
                autoComplete="new-password"
                required
                minLength={8}
                value={newPassword}
                onChange={(e) => setNewPassword(e.target.value)}
              />
              <Field
                label="New password again"
                type="password"
                autoComplete="new-password"
                required
                value={confirm}
                onChange={(e) => setConfirm(e.target.value)}
              />
              {pwError ? <Note tone="danger">{pwError}</Note> : null}
              <PillButton type="submit" size="md" disabled={pwPending}>
                {pwPending ? "Saving…" : "Save password"}
              </PillButton>
            </form>
          )}
        </Sheet>
      ) : null}
    </>
  );
}
