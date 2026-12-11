// The session slot in a bare page, fed by the in-page preview host. Query: `session-preview=<scenario>`,
// and `theme=light|dark`. A zoom level is a smaller viewport at the same pixel density, as the app's zoom factor does.

import { useEffect, useMemo, useState } from "react";
import { applyThemeMode, type SlotChrome, type ThemeMode, TooltipProvider } from "../../kit";
import { HostDataProvider } from "../data";
import { SessionSlot } from "../modules/session/SessionSlot";
import { SubagentsSlot } from "../modules/session/SubagentsSlot";
import { type SlotActions, SlotActionsProvider, SlotChromeProvider, type SlotPane } from "../slot";
import { agyWorkerScenario } from "./agyWorkerScenario";
import { foldScenario } from "./foldScenario";
import { createPreviewHost, type PreviewHost } from "./previewHost";
import { quotaBetweenScenario } from "./quotaScenario";
import {
  claudeParityScenario,
  codeChangeScenario,
  compactedScenario,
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
  stressScenario,
  transcriptScenario,
  unsupportedNoticeScenario,
  vendorExitScenario,
} from "./scenarios";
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
        scenario === "draft"
          ? draftScenario()
          : scenario === "draft-model-effort"
            ? draftModelEffortScenario()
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
  }, [theme, host, opened]);

  const slotMode = params.get("slot") === "subagents" ? "subagents" : "session";
  const [subagentsPane, setSubagentsPane] = useState<SlotPane>(() => ({
    id: "p-subagents",
    kind: "subagents",
    title: "Subagents",
    subtitle: "fugue · Fix the guard test",
    sessionId: SESSION_ID,
  }));

  const actions = useMemo<SlotActions>(
    () => ({
      openInThisSlot: (pane) => {
        opened.push({ in: "this", pane });
        if (slotMode === "subagents" && pane.kind === "subagents") setSubagentsPane({ ...pane, id: "p-subagents" });
      },
      openInNewSlot: (pane) => void opened.push({ in: "new", pane }),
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

  return (
    <TooltipProvider>
      <HostDataProvider data={host.data}>
        <SlotActionsProvider actions={actions}>
          <SlotChromeProvider chrome={chrome}>
            <div className="h-screen bg-app-bg p-1">{slotMode === "subagents" ? <SubagentsSlot pane={subagentsPane} /> : <SessionSlot pane={pane} />}</div>
          </SlotChromeProvider>
        </SlotActionsProvider>
      </HostDataProvider>
    </TooltipProvider>
  );
}
