import { Link, NavLink, Outlet, Route, Routes } from "react-router";
import { fetchMe } from "./api";
import { Empty } from "./components/ui";
import { Data } from "./pages/Data";
import { Exceptions } from "./pages/Exceptions";
import { Invoices } from "./pages/Invoices";
import { Overview } from "./pages/Overview";
import { useLoad } from "./useLoad";

/** Who the proxy signed in; every action taken here is recorded under this name. */
function SignedIn() {
  const [me] = useLoad((s) => fetchMe(s), "me");
  if (me.state !== "ok") return null;
  return (
    <span className="signed-in" title="Approvals and changes are recorded under this name">
      Signed in as <strong>{me.data.user}</strong>
    </span>
  );
}

function Layout() {
  return (
    <>
      <header className="topbar">
        <div className="topbar-inner">
          <Link to="/" className="brand" aria-label="LedgerLoop overview">
            <svg className="brand-mark" viewBox="0 0 24 24" aria-hidden="true">
              <rect width="24" height="24" rx="6" />
              <path d="M7 6v12h10" />
              <circle cx="16" cy="9" r="2.2" />
            </svg>
            <span className="brand-text">LedgerLoop</span>
          </Link>
          <nav aria-label="Main">
            <NavLink to="/" end>
              Overview
            </NavLink>
            <NavLink to="/exceptions">Exceptions</NavLink>
            <NavLink to="/invoices">Invoices</NavLink>
            <NavLink to="/data">Data</NavLink>
          </nav>
          <span className="env-tag" title="Every figure comes from synthetic data">
            Demo data
          </span>
          <SignedIn />
        </div>
      </header>
      <main>
        <Outlet />
      </main>
    </>
  );
}

export function App() {
  return (
    <Routes>
      <Route element={<Layout />}>
        <Route index element={<Overview />} />
        <Route path="exceptions" element={<Exceptions />} />
        <Route path="invoices" element={<Invoices />} />
        <Route path="data" element={<Data />} />
        <Route
          path="*"
          element={
            <Empty title="Page not found">
              <Link to="/">Back to the overview</Link>
            </Empty>
          }
        />
      </Route>
    </Routes>
  );
}
