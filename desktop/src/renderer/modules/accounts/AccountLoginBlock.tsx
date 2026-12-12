import { ExternalLink } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Badge, Button, Separator, TextField, Tooltip } from "../../../kit";
import { isLoginActive, LOGIN_STATE_NEEDS_TERMINAL, type LoginEntryVM } from "../../data";
import {
  loginCodeGuidance,
  loginCodeSentLabel,
  loginLinkLabel,
  loginScopeNote,
  loginStatePresentation,
  terminalLoginCommand,
  vendorAcceptsCode,
} from "./accountsHelpers";
import { extractLoginUrls } from "./loginUrls";

export interface AccountLoginBlockProps {
  readonly vendor: string;
  readonly login: LoginEntryVM;
  readonly onSubmitCode: (vendor: string, loginId: string, code: string) => Promise<boolean>;
  readonly onDismiss: (vendor: string) => void;
  readonly onOpenUrl: (url: string) => void;
}

/**
 * In-card login flow block (DA-E18):
 * - Visible while login is running (or showing a failure/actionable outcome).
 * - For AcceptsCode vendors, renders masked secret input + Submit immediately
 *   when login starts (never waits for CLI prompt text).
 * - CLI stdout/stderr is rendered strictly as untrusted plain text; extracted
 *   public `https:` URLs are explicit-click buttons with destination hostnames,
 *   never raw URLs and never auto-opened.
 */
export function AccountLoginBlock({ vendor, login, onSubmitCode, onDismiss, onOpenUrl }: AccountLoginBlockProps) {
  const active = isLoginActive(login);
  const acceptsCode = vendorAcceptsCode(vendor);
  const presentation = loginStatePresentation(vendor, login);
  const scopeNote = loginScopeNote(vendor);
  const urls = extractLoginUrls(login.prompt);

  // Secret code lives only in local component state; cleared immediately on
  // successful submit for the same attempt or whenever the login ends/changes.
  const [code, setCode] = useState("");
  const currentLoginIdRef = useRef(login.loginId);
  currentLoginIdRef.current = login.loginId;

  useEffect(() => {
    if (!active) setCode("");
  }, [active]);

  useEffect(() => {
    void login.loginId;
    setCode("");
  }, [login.loginId]);

  const handleSubmit = async () => {
    const trimmed = code.trim();
    const attemptId = login.loginId;
    if (!trimmed || !attemptId || login.submittingCode) return;
    const accepted = await onSubmitCode(vendor, attemptId, trimmed);
    if (accepted && currentLoginIdRef.current === attemptId) {
      setCode("");
    }
  };

  return (
    <div data-part="account-login-block" data-login-state={login.state} className="flex flex-col gap-sm pt-xs">
      <Separator orientation="horizontal" />

      <div className="flex flex-wrap items-center justify-between gap-sm pt-xs">
        <div className="flex min-w-[min(160px,100%)] flex-1 flex-wrap items-center gap-sm">
          <Badge variant={presentation.badgeVariant} status={presentation.badgeStatus}>
            {presentation.badgeText}
          </Badge>
          <span className="min-w-0 text-small text-fg">{presentation.summary}</span>
        </div>
        {!active ? (
          <Button variant="ghost" size="sm" className="shrink-0" onClick={() => onDismiss(vendor)}>
            Dismiss
          </Button>
        ) : null}
      </div>

      {login.state === LOGIN_STATE_NEEDS_TERMINAL ? (
        <div className="font-mono text-code-small text-fg">Terminal command: {terminalLoginCommand(vendor)}</div>
      ) : null}

      {active && acceptsCode ? (
        <div data-part="login-code-controls" className="flex flex-col gap-xs pt-xxs">
          <p className="text-small text-fg">{loginCodeGuidance(vendor)}</p>
          {scopeNote ? (
            <p data-part="login-scope-note" className="text-small text-fg-muted">
              {scopeNote}
            </p>
          ) : null}
          <div className="flex flex-wrap items-start gap-sm">
            <div className="min-w-[min(160px,100%)] flex-1">
              <TextField
                variant="secret"
                noReveal
                placeholder="Paste code here…"
                value={code}
                onValueChange={setCode}
                onSubmit={() => void handleSubmit()}
                error={login.codeError || undefined}
                disabled={login.submittingCode}
                ariaLabel="Login code"
              />
            </div>
            <Button
              variant="primary"
              size="md"
              busy={login.submittingCode}
              disabled={!login.loginId || code.trim().length === 0 || login.submittingCode}
              onClick={() => void handleSubmit()}
            >
              Submit
            </Button>
          </div>
          {login.codeSent ? (
            <p data-part="login-code-sent" className="text-small text-fg-muted">
              {loginCodeSentLabel(vendor)}
            </p>
          ) : null}
        </div>
      ) : null}

      {login.prompt ? (
        <div data-part="login-cli-output" className="flex flex-col gap-xxs pt-xxs">
          <span className="text-caption text-fg-subtle">CLI output (untrusted plain text):</span>
          <pre className="m-0 max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-md border border-border-subtle bg-canvas-bg p-md font-mono text-code-small text-fg">
            {login.prompt}
          </pre>
        </div>
      ) : null}

      {urls.length > 0 ? (
        <div data-part="login-https-links" className="flex flex-wrap items-center gap-xs">
          {urls.map((item) => {
            const baseLabel = loginLinkLabel(vendor);
            const buttonLabel = urls.length > 1 ? `${baseLabel} · ${item.hostname}` : baseLabel;
            return (
              <Tooltip key={item.url} content={`Opens ${item.hostname} in browser`}>
                <Button
                  variant="secondary"
                  size="sm"
                  data-hostname={item.hostname}
                  icon={<ExternalLink className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                  onClick={() => onOpenUrl(item.url)}
                >
                  {buttonLabel}
                </Button>
              </Tooltip>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
