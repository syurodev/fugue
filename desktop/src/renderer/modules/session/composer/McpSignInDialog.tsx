import { ExternalLink } from "lucide-react";
import { useState } from "react";
import { Button, Dialog, TextField } from "../../../../kit";
import { clearMcpAuthFlow, openSafeHttpsUrl, setMcpAuthCallback, useMcpAuthFlow } from "../../../data";

export interface McpSignInDialogProps {
  readonly sessionId: string;
  /** The server being signed in to; null keeps the dialog closed. */
  readonly server: string | null;
  readonly disabled: boolean;
  /** Dismiss without discarding the flow: the URL and pasted callback stay for the next open. */
  readonly onDismiss: () => void;
  readonly onSubmitOAuthCallback: (name: string, callbackUrl: string) => Promise<void>;
}

/**
 * The OAuth paste step, in a small dialog so the popover does not grow. The flow lives in a store keyed by
 * session and server: closing the dialog or the popover keeps it; only success or Cancel clears it.
 */
export function McpSignInDialog({ sessionId, server, disabled, onDismiss, onSubmitOAuthCallback }: McpSignInDialogProps) {
  const flow = useMcpAuthFlow(sessionId, server);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const open = server !== null && flow !== undefined;
  const callbackUrl = flow?.callbackUrl ?? "";
  const expected = flow?.result.callbackExpected ?? false;

  const openSignIn = () => {
    if (!flow) return;
    const res = openSafeHttpsUrl(flow.result.authUrl);
    setError(res.ok ? null : res.error);
  };

  const submit = async () => {
    const trimmed = callbackUrl.trim();
    if (!server || trimmed === "") return;
    setSubmitting(true);
    setError(null);
    try {
      await onSubmitOAuthCallback(server, trimmed);
      clearMcpAuthFlow(sessionId, server);
      onDismiss();
    } catch (err) {
      setError(err instanceof Error ? err.message : "OAuth callback failed");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) {
          setError(null);
          onDismiss();
        }
      }}
      title={server ? `Sign in to ${server}` : "Sign in"}
      description={
        expected ? "Open the sign-in page, approve access, then paste the address you land on." : "Open the sign-in page and finish in your browser."
      }
      primaryLabel="Submit"
      onPrimary={expected ? () => void submit() : undefined}
      primaryDisabled={disabled || callbackUrl.trim() === ""}
      busy={submitting}
      onCancel={() => {
        if (server) clearMcpAuthFlow(sessionId, server);
        setError(null);
        onDismiss();
      }}
    >
      <div data-part="mcp-sign-in" className="flex flex-col gap-lg pb-sm">
        {flow?.result.authUrl ? (
          <div>
            <Button size="sm" variant="secondary" icon={<ExternalLink className="size-[var(--icon-sm)]" aria-hidden />} onClick={openSignIn}>
              Open sign-in page
            </Button>
          </div>
        ) : null}
        {expected && server ? (
          <TextField
            variant="secret"
            label="Callback URL"
            placeholder="Paste OAuth callback URL"
            ariaLabel={`OAuth callback URL for ${server}`}
            value={callbackUrl}
            onValueChange={(v) => setMcpAuthCallback(sessionId, server, v)}
            onSubmit={() => void submit()}
          />
        ) : null}
        {error ? (
          <p role="alert" className="m-0 text-small text-tone-danger-fg">
            {error}
          </p>
        ) : null}
      </div>
    </Dialog>
  );
}
