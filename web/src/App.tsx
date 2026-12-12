import { Link, NavLink, Outlet, Route, Routes } from "react-router";
import { Empty } from "./components/ui";
import { Exceptions } from "./pages/Exceptions";
import { Invoices } from "./pages/Invoices";
import { Overview } from "./pages/Overview";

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
          </nav>
          <span className="env-tag" title="Every figure comes from synthetic data">
            Demo data
          </span>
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
