import { Plug } from "lucide-react";
import { useEffect, useState } from "react";
import { Popover } from "../../../../kit";
import {
  clearMcpAuthFlow,
  clearMcpAuthFlowsForSession,
  describeMcpSummary,
  getMcpAuthFlow,
  type McpAuthResultVM,
  type McpServerStatusVM,
  mcpStateOf,
  startMcpAuthFlow,
  summarizeMcp,
} from "../../../data";
import { ChipButton } from "./ChipButton";
import { McpPopoverContent } from "./McpPopoverContent";
import { McpSignInDialog } from "./McpSignInDialog";

export interface McpStatusChipProps {
  readonly sessionId: string;
  readonly servers: readonly McpServerStatusVM[];
  readonly isLoading: boolean;
  readonly disabled: boolean;
  readonly error: Error | null;
  readonly busyServer?: string;
  readonly onRefresh: () => void;
  readonly onToggle: (name: string, enabled: boolean) => void;
  readonly onReconnect: (name: string) => void;
  readonly onAuthenticate: (name: string) => Promise<McpAuthResultVM>;
  readonly onSubmitOAuthCallback: (name: string, callbackUrl: string) => Promise<void>;
}

/** Compact MCP server status chip; its popover groups servers by state and drives Toggle, Retry and OAuth sign-in. */
export function McpStatusChip({
  sessionId,
  servers,
  isLoading,
  disabled,
  error,
  busyServer,
  onRefresh,
  onToggle,
  onReconnect,
  onAuthenticate,
  onSubmitOAuthCallback,
}: McpStatusChipProps) {
  const [open, setOpen] = useState(false);
  const [signInFor, setSignInFor] = useState<string | null>(null);
  const [authError, setAuthError] = useState<string | null>(null);

  const summary = summarizeMcp(servers);
  const description = describeMcpSummary(summary);
  const suffix = servers.length > 0 ? `${summary.connected}/${summary.total}` : undefined;

  // A closed session can no longer sign in: drop its flows (URLs, pasted callbacks) instead of keeping them for the app's lifetime.
  useEffect(() => {
    if (disabled) clearMcpAuthFlowsForSession(sessionId);
  }, [disabled, sessionId]);

  // A server that connected has finished signing in, whichever way: drop its flow and close the dialog.
  useEffect(() => {
    for (const s of servers) {
      if (mcpStateOf(s.status) !== "connected") continue;
      if (getMcpAuthFlow(sessionId, s.name)) {
        clearMcpAuthFlow(sessionId, s.name);
        setAuthError(null);
      }
      setSignInFor((current) => (current === s.name ? null : current));
    }
  }, [servers, sessionId]);

  const signIn = async (name: string) => {
    setAuthError(null);
    if (!getMcpAuthFlow(sessionId, name)) {
      try {
        startMcpAuthFlow(sessionId, name, await onAuthenticate(name));
      } catch (err) {
        setAuthError(err instanceof Error ? err.message : "Authentication failed");
        return;
      }
    }
    setOpen(false);
    setSignInFor(name);
  };

  return (
    <>
      <Popover
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          if (next) onRefresh();
          else setAuthError(null);
        }}
        side="top"
        className="flex max-h-[min(60vh,480px)] w-[400px] max-w-[400px] flex-col p-0"
        trigger={
          <ChipButton
            data-part="mcp-status-chip"
            icon={<Plug className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
            label="MCP"
            suffix={suffix}
            warning={summary.attention > 0}
            aria-label={servers.length > 0 ? `MCP servers: ${description}` : "MCP servers"}
            title={servers.length > 0 ? description : "MCP servers"}
          />
        }
      >
        <McpPopoverContent
          sessionId={sessionId}
          servers={servers}
          isLoading={isLoading}
          disabled={disabled}
          error={error}
          authError={authError}
          busyServer={busyServer}
          onRefresh={onRefresh}
          onToggle={onToggle}
          onReconnect={onReconnect}
          onSignIn={(name) => void signIn(name)}
        />
      </Popover>
      <McpSignInDialog
        sessionId={sessionId}
        server={signInFor}
        disabled={disabled}
        onDismiss={() => setSignInFor(null)}
        onSubmitOAuthCallback={async (name, callbackUrl) => {
          await onSubmitOAuthCallback(name, callbackUrl);
          setAuthError(null);
        }}
      />
    </>
  );
}
