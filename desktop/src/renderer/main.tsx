import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import "../kit/tokens.css";
import { App } from "./App";
import { selectPreview } from "./previewGate";
import { connectToHost } from "./rpc/connection";

const KitShowcase = lazy(() => import("./KitShowcase").then((mod) => ({ default: mod.KitShowcase })));
const SessionPreview = lazy(() => import("./preview/SessionPreview").then((mod) => ({ default: mod.SessionPreview })));
const AppFramePreview = lazy(() => import("./preview/AppFrameWithHost").then((mod) => ({ default: mod.AppFrameWithHost })));
const HostFramePreview = lazy(() => import("./preview/HostFramePreview").then((mod) => ({ default: mod.HostFramePreview })));
const TeamPreview = lazy(() => import("./preview/teamPreview").then((mod) => ({ default: mod.TeamPreview })));
const InboxPreview = lazy(() => import("./preview/inboxPreview").then((mod) => ({ default: mod.InboxPreview })));
const WorkspacePreview = lazy(() => import("./preview/workspacePreview").then((mod) => ({ default: mod.WorkspacePreview })));
const VaultPreview = lazy(() => import("./preview/vaultPreview").then((mod) => ({ default: mod.VaultPreview })));
const AccountsPreview = lazy(() => import("./preview/accountsPreview").then((mod) => ({ default: mod.AccountsPreview })));
const FailurePreview = lazy(() => import("./preview/failurePreview").then((mod) => ({ default: mod.FailurePreview })));
const MemoryPreview = lazy(() => import("./preview/memoryPreview").then((mod) => ({ default: mod.MemoryPreview })));
const DatabasePreview = lazy(() => import("./preview/databasePreview").then((mod) => ({ default: mod.DatabasePreview })));
const ApiPreview = lazy(() => import("./preview/apiPreview").then((mod) => ({ default: mod.ApiPreview })));
const SshPreview = lazy(() => import("./preview/sshPreview").then((mod) => ({ default: mod.SshPreview })));
const WorkitemsPreview = lazy(() => import("./preview/workitemsPreview").then((mod) => ({ default: mod.WorkitemsPreview })));

const root = document.getElementById("root");
if (!root) throw new Error("the page has no #root element");

const preview = selectPreview(window.location);

createRoot(root).render(
  <StrictMode>
    {preview === "showcase" ? (
      <Suspense fallback={null}>
        <KitShowcase />
      </Suspense>
    ) : preview === "session-preview" ? (
      <Suspense fallback={null}>
        <SessionPreview />
      </Suspense>
    ) : preview === "app-frame" ? (
      <Suspense fallback={null}>
        <AppFramePreview />
      </Suspense>
    ) : preview === "app-host" ? (
      <Suspense fallback={null}>
        <HostFramePreview />
      </Suspense>
    ) : preview === "inbox-preview" ? (
      <Suspense fallback={null}>
        <InboxPreview />
      </Suspense>
    ) : preview === "vault-preview" ? (
      <Suspense fallback={null}>
        <VaultPreview />
      </Suspense>
    ) : preview === "team-preview" ? (
      <Suspense fallback={null}>
        <TeamPreview />
      </Suspense>
    ) : preview === "workspace-preview" ? (
      <Suspense fallback={null}>
        <WorkspacePreview />
      </Suspense>
    ) : preview === "accounts-preview" ? (
      <Suspense fallback={null}>
        <AccountsPreview />
      </Suspense>
    ) : preview === "failure-preview" ? (
      <Suspense fallback={null}>
        <FailurePreview />
      </Suspense>
    ) : preview === "workitems-preview" ? (
      <Suspense fallback={null}>
        <WorkitemsPreview />
      </Suspense>
    ) : preview === "database-preview" ? (
      <Suspense fallback={null}>
        <DatabasePreview />
      </Suspense>
    ) : preview === "api-preview" ? (
      <Suspense fallback={null}>
        <ApiPreview />
      </Suspense>
    ) : preview === "ssh-preview" ? (
      <Suspense fallback={null}>
        <SshPreview />
      </Suspense>
    ) : preview === "memory-preview" ? (
      <Suspense fallback={null}>
        <MemoryPreview />
      </Suspense>
    ) : (
      <App connection={connectToHost()} />
    )}
  </StrictMode>,
);
