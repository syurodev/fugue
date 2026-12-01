import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import "../kit/tokens.css";
import { App } from "./App";
import { connectToHost } from "./rpc/connection";

const KitShowcase = lazy(() => import("./KitShowcase").then((mod) => ({ default: mod.KitShowcase })));

const root = document.getElementById("root");
if (!root) throw new Error("the page has no #root element");

const isShowcase = new URLSearchParams(window.location.search).has("showcase");

createRoot(root).render(
  <StrictMode>
    {isShowcase ? (
      <Suspense fallback={null}>
        <KitShowcase />
      </Suspense>
    ) : (
      <App connection={connectToHost()} />
    )}
  </StrictMode>,
);
