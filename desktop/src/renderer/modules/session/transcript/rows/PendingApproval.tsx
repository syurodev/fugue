import { ApprovalCard, type ApprovalRisk, Button } from "../../../../../kit";
import { type PendingInteractionVM, useAnswerInteraction } from "../../../../data";
import { resolveCardConfirmAnswers } from "../../../inbox/inboxHelpers";
import { useSessionContext } from "../SessionContext";

const RISK: Readonly<Record<string, ApprovalRisk>> = { read: "low", write: "medium", destructive: "high", external: "high" };

const ALLOWED_SESSION = "allowed_session";
const DENIED = "denied";

/**
 * A pending request of this session at the end of the transcript. A tool approval is answered
 * here; a question or selection needs its own form, so it points to the inbox.
 */
export function PendingApproval({ request }: { readonly request: PendingInteractionVM }) {
  const answer = useAnswerInteraction();
  const { openInbox } = useSessionContext();
  const offers = new Set(request.offeredOutcomes);
  const respond = (outcome: string, optionId?: string) =>
    answer.mutate({ requestId: request.requestId, incarnation: request.incarnation, outcome, ...(optionId ? { optionId } : {}) });
  const actions = resolveCardConfirmAnswers(request);
  const allow = actions.allow;

  if (request.kind !== "confirm") {
    return (
      <div data-part="pending-question" className="flex items-center justify-between gap-md rounded-md bg-tone-warning-bg px-sm py-xs">
        <span className="min-w-0 truncate text-body text-fg">Asked you: {request.summary}</span>
        <Button size="xs" variant="ghost" onClick={openInbox}>
          Answer
        </Button>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-xs">
      <ApprovalCard
        toolName={request.tool}
        summary={request.summary}
        commandPreview={request.detail || request.body || undefined}
        risk={RISK[request.risk] ?? "medium"}
        busy={answer.isPending}
        onAllow={allow ? () => respond(allow.outcome, allow.optionId) : undefined}
        onAllowSession={actions.allowSession && offers.has(ALLOWED_SESSION) ? () => respond(ALLOWED_SESSION) : undefined}
        onDeny={actions.deny ? () => respond(DENIED) : undefined}
      />
      {answer.error ? <p className="m-0 text-small text-status-danger">{answer.error.message}</p> : null}
    </div>
  );
}
