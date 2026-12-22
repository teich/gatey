import { useAuth } from "../auth/AuthContext";

export function NoHouseholdPage() {
  const { me, signOut } = useAuth();
  return (
    <main className="flex min-h-dvh items-center justify-center bg-slate-100 p-4">
      <div className="w-full max-w-md rounded-2xl border border-slate-200 bg-white p-6 text-center shadow-sm">
        <h1 className="text-xl font-semibold text-slate-900">No household assigned</h1>
        <p className="mt-2 text-sm text-slate-600">
          {me?.user.name || "Your account"} is signed in, but an administrator has not assigned you to a household yet.
        </p>
        <button
          type="button"
          onClick={() => void signOut()}
          className="mt-5 rounded-xl bg-slate-900 px-4 py-2.5 text-sm font-semibold text-white hover:bg-slate-800"
        >
          Sign out
        </button>
      </div>
    </main>
  );
}
