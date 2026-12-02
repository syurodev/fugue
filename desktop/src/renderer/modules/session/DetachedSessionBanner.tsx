import { AlertTriangle } from "lucide-react";
import { Banner, Button, PanelCard } from "../../../kit";
import { useFailureActions } from "../../data";

export interface DetachedSessionBannerProps {
  readonly sessionId: string;
  readonly disabled?: boolean;
  readonly onResumed?: () => void;
  readonly onClosed?: () => void;
}

/**
 * Actionable detached-session card inside a session slot (desktop-app §6,
 * activation §3). Offers explicit Resume and Close actions guarded against
 * double-click via `useFailureActions`.
 */
export function DetachedSessionBanner({ sessionId, disabled = false, onResumed, onClosed }: DetachedSessionBannerProps) {
  const { busy, error, resumeSession, closeSession } = useFailureActions();
  const actionsDisabled = disabled || busy;

  const handleResume = async () => {
    const ok = await resumeSession(sessionId);
    if (ok) onResumed?.();
  };

  const handleClose = async () => {
    const ok = await closeSession(sessionId);
    if (ok) onClosed?.();
  };

  return (
    <div data-testid="detached-session-banner" className="flex flex-col gap-xs">
      <PanelCard className="border-status-warning bg-tone-warning-bg text-tone-warning-fg">
        <div className="flex flex-wrap items-start justify-between gap-md">
          <div className="flex min-w-0 flex-1 items-start gap-sm">
            <AlertTriangle className="mt-xxs size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />
            <div className="min-w-0 flex-1">
              <div className="text-label">Session detached</div>
              <div className="text-body">
                The host restarted while this session ran. Resume continues it with the vendor&apos;s own resume; Close ends it permanently.
              </div>
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-xs">
            <Button size="sm" variant="primary" disabled={actionsDisabled} data-testid="detached-resume-btn" onClick={() => void handleResume()}>
              Resume
            </Button>
            <Button size="sm" variant="danger" disabled={actionsDisabled} data-testid="detached-close-btn" onClick={() => void handleClose()}>
              Close
            </Button>
          </div>
        </div>
      </PanelCard>
      {error ? (
        <div data-testid="detached-action-error">
          <Banner kind={error.tone} title={error.title} message={error.message} />
        </div>
      ) : null}
    </div>
  );
}
