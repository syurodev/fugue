import { ExternalLink, Plug, RotateCw } from "lucide-react";
import { useState } from "react";
import { Badge, Button, Popover, Spinner, type StatusKind, Switch, TextField } from "../../../../kit";
import { type McpAuthResultVM, type McpServerStatusVM, openSafeHttpsUrl } from "../../../data";
import { ChipButton } from "./ChipButton";

function isNeedsAuth(status: string): boolean {
  const s = status.toLowerCase();
  return s === "needs-auth" || s === "needs_auth";
}

function isConnected(status: string): boolean {
  return status.toLowerCase() === "connected";
}

function statusKind(status: string): StatusKind | null {
  const s = status.toLowerCase();
  if (s === "connected") return "success";
  if (isNeedsAuth(s)) return "warning";
  if (s === "failed" || s === "error") return "danger";
  return null;
}

function statusLabel(status: string): string {
  if (isNeedsAuth(status)) return "needs auth";
  return status || "unknown";
}

export interface McpStatusChipProps {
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

/** Compact MCP server status chip with live Toggle, Reconnect, and OAuth Sign-in popover. */
export function McpStatusChip({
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
  const [authFlow, setAuthFlow] = useState<{ readonly name: string; readonly result: McpAuthResultVM } | null>(null);
  const [callbackUrl, setCallbackUrl] = useState("");
  const [authError, setAuthError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const connectedCount = servers.filter((s) => isConnected(s.status)).length;
  const needsAuthCount = servers.filter((s) => isNeedsAuth(s.status)).length;
  const suffix = servers.length > 0 ? `${connectedCount}/${servers.length}` : undefined;

  const clearAuth = () => {
    setAuthFlow(null);
    setCallbackUrl("");
    setAuthError(null);
  };

  const startAuth = async (name: string) => {
    setAuthError(null);
    try {
      const result = await onAuthenticate(name);
      setAuthFlow({ name, result });
      setCallbackUrl("");
    } catch (err) {
      setAuthError(err instanceof Error ? err.message : "Authentication failed");
    }
  };

  const submitCallback = async (name: string) => {
    const trimmed = callbackUrl.trim();
    if (!trimmed) return;
    setSubmitting(true);
    setAuthError(null);
    try {
      await onSubmitOAuthCallback(name, trimmed);
      clearAuth();
    } catch (err) {
      setAuthError(err instanceof Error ? err.message : "OAuth callback failed");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (next) onRefresh();
        else clearAuth();
      }}
      side="top"
      className="w-[340px] p-md"
      trigger={
        <ChipButton
          data-part="mcp-status-chip"
          icon={<Plug className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
          label="MCP"
          suffix={suffix}
          warning={needsAuthCount > 0}
          aria-label={needsAuthCount > 0 ? `MCP servers (${needsAuthCount} need auth)` : "MCP servers"}
          title={needsAuthCount > 0 ? `${needsAuthCount} MCP server(s) need authentication` : "MCP servers"}
        />
      }
    >
      <div data-part="mcp-status-popover" className="flex flex-col gap-md">
        <div className="flex items-center justify-between gap-sm">
          <span className="text-label text-fg">MCP servers</span>
          <Button size="xs" variant="ghost" aria-label="Refresh MCP servers" title="Refresh" onClick={onRefresh} disabled={isLoading}>
            {isLoading ? <Spinner size="xs" label="Loading MCP servers" /> : <RotateCw className="size-[var(--icon-xs)]" aria-hidden />}
          </Button>
        </div>

        {error ? <p className="m-0 text-small text-status-danger">{error.message}</p> : null}
        {authError ? <p className="m-0 text-small text-status-danger">{authError}</p> : null}

        {servers.length === 0 ? (
          <p className="m-0 text-small text-fg-muted">{isLoading ? "Checking MCP servers…" : "No MCP servers configured."}</p>
        ) : (
          <div className="flex max-h-[260px] flex-col gap-sm overflow-y-auto">
            {servers.map((server) => {
              const enabled = server.status.toLowerCase() !== "disabled";
              const needsAuth = isNeedsAuth(server.status);
              const busy = busyServer === server.name;
              const activeAuth = authFlow?.name === server.name ? authFlow.result : null;
              const kind = statusKind(server.status);
              return (
                <div key={server.name} data-part="mcp-server-row" className="flex flex-col gap-xs rounded-md border border-border-subtle p-sm">
                  <div className="flex items-center justify-between gap-sm">
                    <div className="flex min-w-0 items-center gap-xs">
                      <span className="truncate text-body font-medium text-fg">{server.name}</span>
                      <Badge variant={kind ? "status" : "neutral"} status={kind ?? undefined}>
                        {statusLabel(server.status)}
                      </Badge>
                    </div>
                    <div className="flex shrink-0 items-center gap-xs">
                      <Button
                        size="xs"
                        variant="ghost"
                        disabled={disabled || busy}
                        onClick={() => onReconnect(server.name)}
                        aria-label={`Reconnect ${server.name}`}
                      >
                        Reconnect
                      </Button>
                      <Switch
                        checked={enabled}
                        disabled={disabled || busy}
                        aria-label={`Toggle ${server.name}`}
                        onCheckedChange={(next) => onToggle(server.name, next)}
                      />
                    </div>
                  </div>

                  {needsAuth ? (
                    <div className="flex flex-col gap-xs border-t border-border-subtle pt-xs">
                      <div className="flex items-center justify-between gap-xs">
                        <span className="text-caption text-fg-muted">Authentication required</span>
                        {!activeAuth ? (
                          <Button size="xs" variant="secondary" disabled={disabled || busy} onClick={() => void startAuth(server.name)}>
                            Sign in
                          </Button>
                        ) : activeAuth.authUrl ? (
                          <Button
                            size="xs"
                            variant="secondary"
                            onClick={() => {
                              const res = openSafeHttpsUrl(activeAuth.authUrl);
                              if (!res.ok) setAuthError(res.error);
                            }}
                          >
                            <ExternalLink className="mr-xs size-[var(--icon-xs)]" aria-hidden />
                            Open sign-in
                          </Button>
                        ) : null}
                      </div>

                      {activeAuth?.callbackExpected ? (
                        <div className="flex items-center gap-xs">
                          <TextField
                            variant="secret"
                            placeholder="Paste OAuth callback URL"
                            aria-label={`OAuth callback URL for ${server.name}`}
                            value={callbackUrl}
                            onValueChange={setCallbackUrl}
                            className="min-w-0 flex-1"
                          />
                          <Button
                            size="xs"
                            variant="primary"
                            disabled={disabled || submitting || callbackUrl.trim() === ""}
                            onClick={() => void submitCallback(server.name)}
                          >
                            Submit
                          </Button>
                        </div>
                      ) : null}
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </Popover>
  );
}
