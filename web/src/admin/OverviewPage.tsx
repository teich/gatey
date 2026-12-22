import { useEffect, useState } from "react";
import { Link, useOutletContext } from "react-router-dom";
import { AlertTriangle, ArrowRight, House, Ticket, Users } from "lucide-react";
import { apiFetch } from "../api/client";
import type { AdminOverviewResponse } from "../api/generated/AdminOverviewResponse";

export function OverviewPage() {
  const { refreshNonce } = useOutletContext<{ refreshNonce: number }>();
  const [data, setData] = useState<AdminOverviewResponse | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    void apiFetch<AdminOverviewResponse>("/api/admin/overview")
      .then((res) => {
        setData(res);
        setError("");
      })
      .catch((err) => setError(err instanceof Error ? err.message : "Could not load overview."));
  }, [refreshNonce]);

  if (error) return <p className="rounded-xl bg-red-50 p-4 text-sm text-red-700">{error}</p>;
  if (!data) return <p className="text-sm text-slate-500">Loading overview…</p>;

  const cards = [
    {
      label: "Households",
      value: data.householdCount,
      detail: `${data.memberCount} household ${data.memberCount === 1 ? "member" : "members"}`,
      href: "/admin/households",
      icon: House,
    },
    {
      label: "UniFi People",
      value: data.peopleCount,
      detail: `${data.unassignedPeopleCount} need assignment`,
      href: "/admin/people",
      icon: Users,
    },
    {
      label: "Current Visitors",
      value: data.currentVisitorsCount,
      detail: `${data.unassignedVisitorsCount} need assignment`,
      href: "/admin/visitors",
      icon: Ticket,
    },
  ];

  return (
    <div className="space-y-6">
      <div>
        <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Gate access at a glance</p>
        <h1 className="mt-1 text-2xl font-semibold text-slate-900">Overview</h1>
      </div>

      {data.inventoryError ? (
        <div className="rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm text-amber-900">
          <strong>Showing last saved UniFi inventory.</strong> {data.inventoryError}
        </div>
      ) : null}

      <section className="grid gap-4 md:grid-cols-3">
        {cards.map((c) => (
          <Link
            key={c.label}
            to={c.href}
            className="group rounded-2xl border border-slate-200 bg-white p-5 shadow-xs transition hover:border-slate-300"
          >
            <div className="flex items-center justify-between">
              <span className="flex size-9 items-center justify-center rounded-xl bg-slate-100 text-slate-600">
                <c.icon className="size-4" />
              </span>
              <ArrowRight className="size-4 text-slate-400 transition group-hover:translate-x-0.5" />
            </div>
            <p className="mt-4 text-3xl font-semibold tabular-nums text-slate-900">{c.value}</p>
            <p className="mt-1 font-medium text-slate-900">{c.label}</p>
            <p className="mt-0.5 text-sm text-slate-500">{c.detail}</p>
          </Link>
        ))}
      </section>

      {data.drift.length > 0 ? (
        <section className="rounded-2xl border border-amber-200 bg-amber-50 p-5">
          <h2 className="flex items-center gap-2 text-sm font-semibold text-amber-950">
            <AlertTriangle className="size-4 text-amber-600" />
            UniFi Sync Drift Detected ({data.drift.length})
          </h2>
          <p className="mt-1 text-xs text-amber-900">
            These Gatey records no longer match the live UniFi Access controller.
          </p>
          <ul className="mt-3 space-y-2">
            {data.drift.map((d) => (
              <li key={`${d.kind}-${d.id}`} className="rounded-xl bg-white/80 px-3 py-2 text-sm text-amber-950">
                <span className="font-semibold">{d.label}</span>: {d.message}
              </li>
            ))}
          </ul>
        </section>
      ) : null}
    </div>
  );
}
