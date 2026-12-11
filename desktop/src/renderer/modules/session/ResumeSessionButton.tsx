import { Button } from "../../../kit";
import { useFailureActions } from "../../data";

/**
 * Resume in the header of a stopped, resumable session, for someone who wants the process back without sending
 * (FUG-214). Send resumes too; this is the other way in. A refusal shows as the button's tooltip text.
 */
export function ResumeSessionButton({ sessionId }: { readonly sessionId: string }) {
  const { busy, error, resumeSession } = useFailureActions();
  return (
    <Button
      size="sm"
      variant="ghost"
      disabled={busy}
      data-testid="header-resume-btn"
      title={error ? error.message : "Resume this session without sending"}
      onClick={() => void resumeSession(sessionId)}
    >
      {busy ? "Resuming…" : "Resume"}
    </Button>
  );
}
