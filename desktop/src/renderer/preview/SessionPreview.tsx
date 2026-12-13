// The session slot in a bare page, fed by the in-page preview host. Query: `session-preview=<scenario>`,
// and `theme=light|dark`. A zoom level is a smaller viewport at the same pixel density, as the app's zoom factor does.

import { useEffect, useMemo, useState } from "react";
import { applyThemeMode, type SlotChrome, type ThemeMode, TooltipProvider } from "../../kit";
import { HostDataProvider } from "../data";
import { useSlotKeyDispatch } from "../frame/useSlotKeyDispatch";
import { sqlFileAddon } from "../modules/database";
import { FileSlot } from "../modules/file/FileSlot";
import { SessionSlot } from "../modules/session/SessionSlot";
import { SubagentsSlot } from "../modules/session/SubagentsSlot";
import {
  createSlotShortcutRegistry,
  mergeFileTabs,
  type SlotActions,
  SlotActionsProvider,
  SlotChromeProvider,
  type SlotPane,
  SlotShortcutScope,
} from "../slot";
import { agyWorkerScenario } from "./agyWorkerScenario";
import { attachFileDisk, fileEditorScenario } from "./fileEditorScenario";
import { fileRefsScenario } from "./fileRefsScenario";
import { foldScenario } from "./foldScenario";
import { attachLang, langScenario } from "./langScenario";
import { createPreviewHost, type PreviewHost } from "./previewHost";
import { quotaHeavyScenario } from "./quotaHeavyScenario";
import { quotaBetweenScenario } from "./quotaScenario";
import {
  claudeParityScenario,
  codeChangeScenario,
  compactedScenario,
  compactionStatesScenario,
  compactionTurnsScenario,
  draftModelEffortScenario,
  draftScenario,
  ergonomicsScenario,
  hooksScenario,
  linkBadgesScenario,
  liveTurnScenario,
  localImagesScenario,
  markdownScenario,
  mcpPopoverScenario,
  mcpRenderersScenario,
  relayedApprovalScenario,
  requestNoticesScenario,
  richMarkdownScenario,
  SESSION_ID,
  type StoppedKind,
  stoppedScenario,
  stressScenario,
  transcriptScenario,
  unsupportedNoticeScenario,
  vendorExitScenario,
} from "./scenarios";
import { SQL_FILE, sqlFileScenario } from "./sqlFileScenario";
import { runningCommandScenario, SUBAGENT_STATES, type SubagentState, subagentScenario } from "./subagentScenario";
import { taskLinksScenario } from "./taskLinksScenario";

declare global {
  interface Window {
    __fuguePreview?: { host: PreviewHost; opened: unknown[] };
  }
}

const noop = () => undefined;

const SUBAGENT_PREFIX = "subagents-";
const isSubagentScene = (scenario: string): boolean => SUBAGENT_STATES.some((state) => scenario === `${SUBAGENT_PREFIX}${state}`);

export function SessionPreview() {
  const params = new URLSearchParams(window.location.search);
  const scenario = params.get("session-preview") || "transcript";
  const theme: ThemeMode = params.get("theme") === "dark" ? "dark" : "light";

  const host = useMemo(
    () =>
      createPreviewHost(
        scenario.startsWith("stopped-")
          ? stoppedScenario(scenario.slice("stopped-".length) as StoppedKind)
          : scenario === "draft"
            ? draftScenario()
            : scenario === "draft-model-effort"
              ? draftModelEffortScenario()
              : scenario === "file-refs"
                ? fileRefsScenario()
                : scenario === "sql-file"
                  ? sqlFileScenario()
                  : scenario === "file-editor"
                    ? fileEditorScenario()
                    : scenario === "go-to-definition"
                      ? langScenario()
                      : scenario === "ergonomics"
                        ? ergonomicsScenario()
                        : scenario === "mcp-renderers"
                          ? mcpRenderersScenario()
                          : scenario === "tasks" || scenario === "tasks-none"
                            ? taskLinksScenario(scenario === "tasks" ? "five" : "none")
                            : scenario === "claude-parity"
                              ? claudeParityScenario()
                              : scenario === "mcp-popover"
                                ? mcpPopoverScenario()
                                : scenario === "stress"
                                  ? stressScenario()
                                  : scenario === "agy-worker"
                                    ? agyWorkerScenario()
                                    : scenario === "quota-between"
                                      ? quotaBetweenScenario()
                                      : scenario === "agy-quota-heavy" || scenario === "claude-quota-heavy"
                                        ? quotaHeavyScenario(scenario === "agy-quota-heavy" ? "agy" : "claude")
                                        : scenario === "fold" || scenario === "fold-running"
                                          ? foldScenario(scenario === "fold-running")
                                          : scenario === "relayed-approval"
                                            ? relayedApprovalScenario()
                                            : scenario === "link-badges"
                                              ? linkBadgesScenario()
                                              : scenario === "rich-markdown"
                                                ? richMarkdownScenario()
                                                : scenario === "markdown"
                                                  ? markdownScenario()
                                                  : scenario === "local-images"
                                                    ? localImagesScenario()
                                                    : scenario === "request-notices"
                                                      ? requestNoticesScenario()
                                                      : scenario === "unsupported-notice"
                                                        ? unsupportedNoticeScenario()
                                                        : scenario === "compacted"
                                                          ? compactedScenario()
                                                          : scenario === "compaction-states"
                                                            ? compactionStatesScenario()
                                                            : scenario === "compaction-turns"
                                                              ? compactionTurnsScenario()
                                                              : scenario === "hooks"
                                                                ? hooksScenario()
                                                                : scenario === "code-change"
                                                                  ? codeChangeScenario()
                                                                  : scenario === "vendor-exit" || scenario === "vendor-exit-locked"
                                                                    ? vendorExitScenario(scenario === "vendor-exit-locked")
                                                                    : scenario === "live-queued"
                                                                      ? liveTurnScenario("queued", 0)
                                                                      : scenario === "live-requesting"
                                                                        ? liveTurnScenario("requesting", 1284)
                                                                        : scenario === "running-command"
                                                                          ? runningCommandScenario()
                                                                          : isSubagentScene(scenario)
                                                                            ? subagentScenario(scenario.slice(SUBAGENT_PREFIX.length) as SubagentState)
                                                                            : transcriptScenario(),
      ),
    [scenario],
  );
  const opened = useMemo<unknown[]>(() => [], []);
  useEffect(() => {
    applyThemeMode(theme);
    window.__fuguePreview = { host, opened };
    if (scenario === "file-editor" || scenario === "go-to-definition" || scenario === "sql-file") attachFileDisk(host);
    if (scenario === "go-to-definition") attachLang(host);
  }, [theme, host, opened, scenario]);

  const slotMode = params.get("slot") === "subagents" ? "subagents" : "session";
  const [subagentsPane, setSubagentsPane] = useState<SlotPane>(() => ({
    id: "p-subagents",
    kind: "subagents",
    title: "Subagents",
    subtitle: "fugue · Fix the guard test",
    sessionId: SESSION_ID,
  }));

  // The File slot a session opens beside itself (FUG-261): the preview keeps its pane the way the grid does.
  const [filePane, setFilePane] = useState<SlotPane | null>(() =>
    scenario === "sql-file"
      ? {
          id: "p-file",
          kind: "file",
          title: "File",
          sessionId: SESSION_ID,
          workspaceId: "ws1",
          files: [{ path: SQL_FILE, sql: { connectionId: params.get("conn") ?? "db-orders", schema: "" } }],
          activeFile: SQL_FILE,
        }
      : null,
  );
  const fileActions = useMemo<SlotActions>(
    () => ({
      openInThisSlot: (pane) => setFilePane({ ...pane, id: "p-file" }),
      openInNewSlot: noop,
      close: () => setFilePane(null),
      canClose: true,
      openLatestSession: null,
      newSession: noop,
    }),
    [],
  );

  const actions = useMemo<SlotActions>(
    () => ({
      openInThisSlot: (pane) => {
        opened.push({ in: "this", pane });
        if (slotMode === "subagents" && pane.kind === "subagents") setSubagentsPane({ ...pane, id: "p-subagents" });
      },
      openInNewSlot: (pane) => void opened.push({ in: "new", pane }),
      openBeside: (pane) => {
        opened.push({ in: "beside", pane });
        if (pane.kind !== "file") return;
        setFilePane((prev) => {
          const merged = mergeFileTabs(prev?.files ?? [], pane.files ?? []);
          return { ...pane, id: "p-file", files: merged.files, activeFile: merged.active };
        });
      },
      close: noop,
      canClose: false,
      openLatestSession: null,
      newSession: noop,
    }),
    [opened, slotMode],
  );
  const chrome: SlotChrome = {
    ariaLabel: slotMode === "subagents" ? "Subagents preview" : "Session preview",
    testId: "slot-preview",
    active: true,
    onActivate: noop,
    icon: null,
    title: slotMode === "subagents" ? "Subagents" : scenario === "draft" || scenario === "draft-model-effort" ? "New session" : "fugue · Fix the guard test",
    actions: null,
  };
  const pane: SlotPane = {
    id: "p1",
    kind: "session",
    title: chrome.title,
    sessionId: scenario === "draft" || scenario === "draft-model-effort" ? undefined : SESSION_ID,
  };

  // The frame's one keydown listener, for the File slot alone: slot shortcuts (F12, Back and Forward) work in this page as in the app.
  const shortcuts = useMemo(() => createSlotShortcutRegistry(), []);
  const fileScope = useMemo(() => ({ registry: shortcuts, slotId: "p-file" }), [shortcuts]);
  useSlotKeyDispatch(shortcuts, "p-file");

  const fileChrome: SlotChrome = { ...chrome, ariaLabel: "File preview", testId: "slot-file", title: "File", active: false };

  return (
    <TooltipProvider>
      <HostDataProvider data={host.data}>
        <div className="flex h-screen gap-1 bg-app-bg p-1">
          <SlotActionsProvider actions={actions}>
            <SlotChromeProvider chrome={chrome}>
              <div className="h-full min-w-0 flex-1">{slotMode === "subagents" ? <SubagentsSlot pane={subagentsPane} /> : <SessionSlot pane={pane} />}</div>
            </SlotChromeProvider>
          </SlotActionsProvider>
          {filePane ? (
            <SlotActionsProvider actions={fileActions}>
              <SlotChromeProvider chrome={fileChrome}>
                <SlotShortcutScope.Provider value={fileScope}>
                  <div className="h-full min-w-0 flex-1">
                    <FileSlot pane={filePane} addons={[sqlFileAddon]} />
                  </div>
                </SlotShortcutScope.Provider>
              </SlotChromeProvider>
            </SlotActionsProvider>
          ) : null}
        </div>
      </HostDataProvider>
    </TooltipProvider>
  );
}
