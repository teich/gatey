import { useState } from "react";
import { Link, NavLink, Outlet } from "react-router-dom";
import {
  Activity,
  ArrowLeft,
  History,
  House,
  Key,
  LayoutDashboard,
  PhoneCall,
  RefreshCw,
  Ticket,
  Users,
} from "lucide-react";
import { apiFetch } from "../api/client";
import { useAuth } from "../auth/AuthContext";

const navItems = [
  { to: "/admin", label: "Overview", icon: LayoutDashboard, end: true },
  { to: "/admin/households", label: "Households", icon: House },
  { to: "/admin/people", label: "People", icon: Users },
  { to: "/admin/visitors", label: "Visitors", icon: Ticket },
  { to: "/admin/access", label: "Access History", icon: History },
  { to: "/admin/calls", label: "Calls", icon: PhoneCall },
  { to: "/admin/activity", label: "Audit Log", icon: Activity },
  { to: "/admin/tokens", label: "API Tokens", icon: Key },
];

export function AdminLayout() {
  const { me } = useAuth();
  const [refreshing, setRefreshing] = useState(false);
  const [refreshNote, setRefreshNote] = useState("");
  const [refreshNonce, setRefreshNonce] = useState(0);

  async function refreshInventory() {
    setRefreshing(true);
    setRefreshNote("");
    try {
      await apiFetch("/api/admin/inventory/refresh", { method: "POST" });
      setRefreshNonce((n) => n + 1);
      setRefreshNote("UniFi inventory refreshed.");
      window.setTimeout(() => setRefreshNote(""), 2500);
    } catch (err) {
      setRefreshNote(err instanceof Error ? err.message : "Could not refresh UniFi.");
    } finally {
      setRefreshing(false);
    }
  }

  return (
    <div className="flex min-h-dvh flex-col bg-slate-50 text-slate-900 [color-scheme:light] md:flex-row">
      <aside className="border-b border-slate-200 bg-white md:w-60 md:shrink-0 md:border-r md:border-b-0">
        <div className="flex items-center justify-between border-b border-slate-200 px-4 py-3.5">
          <div className="flex items-center gap-2.5">
            <img src="/gatey-icon-192.png" alt="" className="size-8 rounded-lg" />
            <div>
              <p className="text-sm font-semibold text-slate-900">{me?.siteName || "Gatey"}</p>
              <p className="text-[11px] text-slate-500">Administration</p>
            </div>
          </div>
          <Link to="/" className="inline-flex items-center gap-1 text-xs font-medium text-slate-600 hover:text-slate-900 md:hidden">
            <ArrowLeft className="size-3.5" /> Gate
          </Link>
        </div>

        <nav className="flex gap-1 overflow-x-auto p-2 md:flex-col">
          {navItems.map((item) => (
            <NavLink
              key={item.to}
              to={item.to}
              end={item.end}
              className={({ isActive }) =>
                `flex shrink-0 items-center gap-2.5 rounded-xl px-3 py-2 text-sm font-medium transition ${
                  isActive ? "bg-slate-900 text-white" : "text-slate-700 hover:bg-slate-100"
                }`
              }
            >
              <item.icon className="size-4" />
              {item.label}
            </NavLink>
          ))}
        </nav>

        <div className="hidden border-t border-slate-200 p-3 md:block">
          <Link
            to="/"
            className="flex items-center gap-2 rounded-xl px-3 py-2 text-sm font-medium text-slate-600 hover:bg-slate-100 hover:text-slate-900"
          >
            <ArrowLeft className="size-4" /> Resident Gate View
          </Link>
        </div>
      </aside>

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex items-center justify-between border-b border-slate-200 bg-white px-4 py-3 md:px-6">
          <span className="text-xs text-slate-500">
            {refreshNote || `Signed in as ${me?.user.name || "Admin"}`}
          </span>
          <button
            type="button"
            disabled={refreshing}
            onClick={() => void refreshInventory()}
            className="inline-flex items-center gap-1.5 rounded-xl border border-slate-200 px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50 disabled:opacity-50"
          >
            <RefreshCw className={`size-3.5 ${refreshing ? "animate-spin" : ""}`} />
            Refresh UniFi
          </button>
        </header>

        <main className="mx-auto w-full max-w-6xl flex-1 p-4 md:p-6">
          <Outlet context={{ refreshNonce }} />
        </main>
      </div>
    </div>
  );
}
