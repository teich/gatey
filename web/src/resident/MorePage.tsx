import { useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router-dom";
import { ChevronRight, KeyRound, LogOut, Phone, Shield, Smartphone, X } from "lucide-react";
import { apiFetch } from "../api/client";
import { useAuth } from "../auth/AuthContext";
import { formatPhoneNumber } from "../lib/datetime";

export function MorePage() {
  const { me, signOut } = useAuth();
  const navigate = useNavigate();
  const [pwOpen, setPwOpen] = useState(false);
  const [currentPassword, setCurrentPassword] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [pwError, setPwError] = useState("");
  const [pwDone, setPwDone] = useState(false);
  const [pwPending, setPwPending] = useState(false);

  async function submitPassword(e: FormEvent) {
    e.preventDefault();
    setPwError("");
    if (newPassword.length < 8) {
      setPwError("New password must be at least 8 characters.");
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
    <div className="space-y-4">
      <section className="rounded-2xl border border-slate-200 bg-white p-4 shadow-xs">
        <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Signed in as</p>
        <p className="mt-1 text-base font-semibold text-slate-900">{me?.user.name}</p>
        <p className="text-sm text-slate-500">
          {me?.user.householdName} · @{me?.user.username}
        </p>
      </section>

      <div className="divide-y divide-slate-200 overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-xs">
        <Link to="/shortcuts" className="flex items-center justify-between px-4 py-3.5 hover:bg-slate-50">
          <span className="flex items-center gap-3 text-sm font-medium text-slate-900">
            <Smartphone className="size-4 text-slate-500" />
            Open on arrival (iPhone Shortcut)
          </span>
          <ChevronRight className="size-4 text-slate-400" />
        </Link>

        {me?.gatePhoneNumber ? (
          <a href={`tel:${me.gatePhoneNumber}`} className="flex items-center justify-between px-4 py-3.5 hover:bg-slate-50">
            <span className="flex items-center gap-3 text-sm font-medium text-slate-900">
              <Phone className="size-4 text-slate-500" />
              Call to open ({formatPhoneNumber(me.gatePhoneNumber)})
            </span>
            <ChevronRight className="size-4 text-slate-400" />
          </a>
        ) : null}

        <button
          type="button"
          onClick={() => {
            setPwDone(false);
            setPwError("");
            setPwOpen(true);
          }}
          className="flex w-full items-center justify-between px-4 py-3.5 text-left hover:bg-slate-50"
        >
          <span className="flex items-center gap-3 text-sm font-medium text-slate-900">
            <KeyRound className="size-4 text-slate-500" />
            Change password
          </span>
          <ChevronRight className="size-4 text-slate-400" />
        </button>

        {me?.user.isAdmin ? (
          <Link to="/admin" className="flex items-center justify-between px-4 py-3.5 hover:bg-slate-50">
            <span className="flex items-center gap-3 text-sm font-medium text-slate-900">
              <Shield className="size-4 text-slate-500" />
              Administration
            </span>
            <ChevronRight className="size-4 text-slate-400" />
          </Link>
        ) : null}

        <button
          type="button"
          onClick={async () => {
            await signOut();
            navigate("/sign-in", { replace: true });
          }}
          className="flex w-full items-center gap-3 px-4 py-3.5 text-left text-sm font-medium text-red-600 hover:bg-red-50"
        >
          <LogOut className="size-4" />
          Sign out
        </button>
      </div>

      {pwOpen ? (
        <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/50 p-4 sm:items-center">
          <form onSubmit={submitPassword} className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl">
            <div className="flex items-center justify-between">
              <h3 className="text-lg font-semibold text-slate-900">Change password</h3>
              <button type="button" onClick={() => setPwOpen(false)} className="text-slate-400">
                <X className="size-5" />
              </button>
            </div>
            <div className="mt-4 space-y-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Current password</label>
                <input
                  type="password"
                  required
                  value={currentPassword}
                  onChange={(e) => setCurrentPassword(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">New password</label>
                <input
                  type="password"
                  required
                  minLength={8}
                  value={newPassword}
                  onChange={(e) => setNewPassword(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">Confirm new password</label>
                <input
                  type="password"
                  required
                  value={confirm}
                  onChange={(e) => setConfirm(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              {pwError ? <p className="text-sm text-red-600">{pwError}</p> : null}
              {pwDone ? (
                <p className="text-sm text-emerald-700">Password updated. Other devices were signed out.</p>
              ) : null}
            </div>
            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setPwOpen(false)}
                className="rounded-xl px-4 py-2 text-sm text-slate-600 hover:bg-slate-100"
              >
                Close
              </button>
              <button
                type="submit"
                disabled={pwPending}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white hover:bg-slate-800 disabled:opacity-50"
              >
                {pwPending ? "Saving…" : "Save password"}
              </button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
}
