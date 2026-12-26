// The website: what Hawk is, at /, and its docs, at /docs. It holds no
// session and asks the relay it's on for one thing: if it has a dashboard to
// lead to. On any other host that fails, and there's no link.
import { type JSX, StrictMode, Suspense, lazy, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";

import "@fontsource/ibm-plex-sans/400.css";
import "@fontsource/ibm-plex-sans/500.css";
import "@fontsource/ibm-plex-sans/600.css";
import "@fontsource/ibm-plex-sans/700.css";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";

import "../styles.css";
import "./website.css";
import { Home } from "./Home.js";

const DocsPage = lazy(() => import("../pages/Docs.js").then((module) => ({ default: module.DocsPage })));

// Under a folder on some hosts: "/hawk/" on GitHub Pages.
const BASE = import.meta.env.BASE_URL;

async function findDashboard(): Promise<string | null> {
  const beside = import.meta.env.VITE_HAWK_DASHBOARD;
  if (beside !== undefined) return beside;
  const response = await fetch("/api/version");
  if (!response.ok) return null;
  const { dashboard } = (await response.json()) as { dashboard?: boolean };
  return dashboard === true ? "/dashboard" : null;
}

function Website(): JSX.Element {
  const [dashboard, setDashboard] = useState<string | null>(null);
  useEffect(() => {
    findDashboard().then(setDashboard, () => {});
  }, []);

  const path = `${window.location.pathname}/`.replace(BASE, "").replace(/\/+$/, "");
  if (path === "docs" || path.startsWith("docs/")) {
    return (
      <Suspense fallback={null}>
        <DocsPage home={BASE} dashboard={dashboard} />
      </Suspense>
    );
  }
  if (path === "" || path === "index.html") return <Home dashboard={dashboard} />;
  return (
    <main className="lost">
      <h1>Nothing here</h1>
      <p>
        This page doesn't exist. Go to the <a href={BASE}>start</a> or the <a href={`${BASE}docs`}>docs</a>.
      </p>
    </main>
  );
}

const container = document.getElementById("root");
if (container === null) throw new Error("missing #root element");
createRoot(container).render(
  <StrictMode>
    <Website />
  </StrictMode>,
);
