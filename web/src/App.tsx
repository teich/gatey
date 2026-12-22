import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { AdminLayout } from "./admin/AdminLayout";
import { HouseholdsPage } from "./admin/HouseholdsPage";
import { AccessHistoryPage, ActivityPage, CallsPage, TokensPage } from "./admin/LogsPages";
import { OverviewPage } from "./admin/OverviewPage";
import { PeoplePage } from "./admin/PeoplePage";
import { VisitorsPage } from "./admin/VisitorsPage";
import { AuthProvider, useAuth } from "./auth/AuthContext";
import { NoHouseholdPage } from "./pages/NoHouseholdPage";
import { SignInPage } from "./pages/SignInPage";
import { CodesPage } from "./resident/CodesPage";
import { GatePage } from "./resident/GatePage";
import { NewCodePage } from "./resident/NewCodePage";
import { ResidentLayout } from "./resident/ResidentLayout";
import { SettingsPage } from "./resident/SettingsPage";
import { ShortcutsPage } from "./resident/ShortcutsPage";

function Loading() {
  return <div className="p-8 text-center text-sm text-muted">Loading…</div>;
}

function RequireResident({ children }: { children: React.ReactNode }) {
  const { me, loading } = useAuth();
  if (loading) return <Loading />;
  if (!me) return <Navigate to="/sign-in" replace />;
  if (!me.user.householdId) return <Navigate to="/no-household" replace />;
  return <>{children}</>;
}

function RequireAdmin({ children }: { children: React.ReactNode }) {
  const { me, loading } = useAuth();
  if (loading) return <Loading />;
  if (!me) return <Navigate to="/sign-in" replace />;
  if (!me.user.isAdmin) return <Navigate to="/" replace />;
  return <>{children}</>;
}

export function App() {
  return (
    <AuthProvider>
      <BrowserRouter>
        <Routes>
          <Route path="/sign-in" element={<SignInPage />} />
          <Route path="/no-household" element={<NoHouseholdPage />} />

          <Route
            path="/"
            element={
              <RequireResident>
                <ResidentLayout />
              </RequireResident>
            }
          >
            <Route index element={<GatePage />} />
            <Route path="codes" element={<CodesPage />} />
            <Route path="codes/new" element={<NewCodePage />} />
            <Route path="settings" element={<SettingsPage />} />
            <Route path="more" element={<Navigate to="/settings" replace />} />
            <Route path="shortcuts" element={<ShortcutsPage />} />
          </Route>

          <Route
            path="/admin"
            element={
              <RequireAdmin>
                <AdminLayout />
              </RequireAdmin>
            }
          >
            <Route index element={<OverviewPage />} />
            <Route path="households" element={<HouseholdsPage />} />
            <Route path="people" element={<PeoplePage />} />
            <Route path="visitors" element={<VisitorsPage />} />
            <Route path="access" element={<AccessHistoryPage />} />
            <Route path="calls" element={<CallsPage />} />
            <Route path="activity" element={<ActivityPage />} />
            <Route path="tokens" element={<TokensPage />} />
          </Route>

          <Route path="*" element={<Navigate to="/" replace />} />
        </Routes>
      </BrowserRouter>
    </AuthProvider>
  );
}
