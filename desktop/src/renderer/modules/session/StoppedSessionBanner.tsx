import { AlertTriangle } from "lucide-react";
import { Banner, Button, PanelCard } from "../../../kit";
import { useFailureActions, type VendorSessionVM } from "../../data";
import { stoppedSessionNotice } from "./stoppedSession";

export interface StoppedSessionBannerProps {
  readonly session: Pick<VendorSessionVM, "sessionId" | "state" | "closeReason" | "resumable" | "resumeBlock"> &
    Partial<Pick<VendorSessionVM, "lastTurnUnknown">>;
  /** The code of the transcript's `vendor_exit` notice, when it is loaded and readable. */
  readonly exitCode?: number;
  /** The vendor's display name. */
  readonly vendorLabel?: string;
  /** Opens a new session in the same workspace, root, vendor and model. */
  readonly onNewSession: () => void;
  readonly disabled?: boolean;
  readonly onResumed?: () => void;
  readonly onClosed?: () => void;
}

/**
 * The card of a session whose process has stopped, `detached` or `closed` (desktop-app §6,
 * vendor-runtime §10.1): why it stopped, Resume when the host says it can, New session, and Close for a detached one.
 * It shows only when the stop was a real error or needs attention (`stopNeedsBanner`); a quiet stop has no card, and Send resumes it.
 * Nothing resumes by itself: only Resume or a Send does.
 */
export function StoppedSessionBanner({ session, exitCode, vendorLabel, onNewSession, disabled = false, onResumed, onClosed }: StoppedSessionBannerProps) {
  const { busy, error, resumeSession, closeSession } = useFailureActions();
  const notice = stoppedSessionNotice({ ...session, exitCode, vendorLabel });

  const handleResume = async () => {
    const ok = await resumeSession(session.sessionId);
    if (ok) onResumed?.();
  };

  const handleClose = async () => {
    const ok = await closeSession(session.sessionId);
    if (ok) onClosed?.();
  };

  return (
    <div data-testid="stopped-session-banner" data-state={session.state} className="flex flex-col gap-xs">
      <PanelCard className="border-status-warning bg-tone-warning-bg text-tone-warning-fg">
        <div className="flex flex-wrap items-start justify-between gap-md">
          <div className="flex min-w-[min(180px,100%)] flex-1 items-start gap-sm">
            <AlertTriangle className="mt-xxs size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />
            <div className="min-w-0 flex-1">
              <div className="text-label">{notice.title}</div>
              <div className="text-body" data-testid="stopped-session-reason">
                {notice.reason}
              </div>
              <div className="text-body" data-testid="stopped-session-next">
                {notice.next}
              </div>
            </div>
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-xs">
            {session.resumable ? (
              <Button size="sm" variant="primary" disabled={disabled || busy} data-testid="stopped-resume-btn" onClick={() => void handleResume()}>
                Resume
              </Button>
            ) : null}
            <Button
              size="sm"
              variant={session.resumable ? "secondary" : "primary"}
              disabled={disabled || busy}
              data-testid="stopped-new-session-btn"
              onClick={onNewSession}
            >
              New session
            </Button>
            {session.state === "detached" ? (
              <Button size="sm" variant="danger" disabled={disabled || busy} data-testid="stopped-close-btn" onClick={() => void handleClose()}>
                Close
              </Button>
            ) : null}
          </div>
        </div>
      </PanelCard>
      {error ? (
        <div data-testid="stopped-action-error">
          <Banner kind={error.tone} title={error.title} message={error.message} />
        </div>
      ) : null}
    </div>
  );
}
