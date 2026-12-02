import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import "../kit/tokens.css";
import { App } from "./App";
import { connectToHost } from "./rpc/connection";

const KitShowcase = lazy(() => import("./KitShowcase").then((mod) => ({ default: mod.KitShowcase })));
const AppFramePreview = lazy(() => import("./frame/AppFramePreview").then((mod) => ({ default: mod.AppFramePreview })));
const InboxPreview = lazy(() => import("./inboxPreview").then((mod) => ({ default: mod.InboxPreview })));

const root = document.getElementById("root");
if (!root) throw new Error("the page has no #root element");

const searchParams = new URLSearchParams(window.location.search);
const isShowcase = searchParams.has("showcase");
const isAppFramePreview = searchParams.has("app-frame");
const isInboxPreview = searchParams.has("inbox-preview");

createRoot(root).render(
  <StrictMode>
    {isShowcase ? (
      <Suspense fallback={null}>
        <KitShowcase />
      </Suspense>
    ) : isAppFramePreview ? (
      <Suspense fallback={null}>
        <AppFramePreview />
      </Suspense>
    ) : isInboxPreview ? (
      <Suspense fallback={null}>
        <InboxPreview />
      </Suspense>
    ) : (
      <App connection={connectToHost()} />
    )}
  </StrictMode>,
);
