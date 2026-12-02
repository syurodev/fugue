import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import "../kit/tokens.css";
import { App } from "./App";
import { connectToHost } from "./rpc/connection";

const KitShowcase = lazy(() => import("./KitShowcase").then((mod) => ({ default: mod.KitShowcase })));
const SessionPreview = lazy(() => import("./preview/SessionPreview").then((mod) => ({ default: mod.SessionPreview })));
const AppFramePreview = lazy(() => import("./preview/AppFrameWithHost").then((mod) => ({ default: mod.AppFrameWithHost })));
const HostFramePreview = lazy(() => import("./preview/HostFramePreview").then((mod) => ({ default: mod.HostFramePreview })));
const InboxPreview = lazy(() => import("./preview/inboxPreview").then((mod) => ({ default: mod.InboxPreview })));

const VaultPreview = lazy(() => import("./preview/vaultPreview").then((mod) => ({ default: mod.VaultPreview })));

const root = document.getElementById("root");
if (!root) throw new Error("the page has no #root element");

const searchParams = new URLSearchParams(window.location.search);
const isShowcase = searchParams.has("showcase");
const isAppFramePreview = searchParams.has("app-frame");
const isHostFramePreview = searchParams.has("app-host");
const isInboxPreview = searchParams.has("inbox-preview");
const isSessionPreview = searchParams.has("session-preview");
const isVaultPreview = searchParams.has("vault-preview");

createRoot(root).render(
  <StrictMode>
    {isShowcase ? (
      <Suspense fallback={null}>
        <KitShowcase />
      </Suspense>
    ) : isSessionPreview ? (
      <Suspense fallback={null}>
        <SessionPreview />
      </Suspense>
    ) : isAppFramePreview ? (
      <Suspense fallback={null}>
        <AppFramePreview />
      </Suspense>
    ) : isHostFramePreview ? (
      <Suspense fallback={null}>
        <HostFramePreview />
      </Suspense>
    ) : isInboxPreview ? (
      <Suspense fallback={null}>
        <InboxPreview />
      </Suspense>
    ) : isVaultPreview ? (
      <Suspense fallback={null}>
        <VaultPreview />
      </Suspense>
    ) : (
      <App connection={connectToHost()} />
    )}
  </StrictMode>,
);
