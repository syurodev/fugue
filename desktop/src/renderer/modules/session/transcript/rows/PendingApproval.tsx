import { ApprovalCard, Button } from "../../../../../kit";
import { type PendingInteractionVM, useAnswerInteraction } from "../../../../data";
import { useSessionContext } from "../SessionContext";
import { type ApprovalAnswer, approvalQuickActions, pendingApprovalViewProps } from "./pendingApprovalProps";

/**
 * A pending request of this session at the end of the transcript. A tool approval is answered
 * here (Allow once, Deny, and Allow for session when offered) with the inbox one click away; a
 * question or selection needs its own form, so it points to the inbox.
 */
export function PendingApproval({ request }: { readonly request: PendingInteractionVM }) {
  const answer = useAnswerInteraction();
  const { openInbox } = useSessionContext();
  const respond = ({ outcome, optionId }: ApprovalAnswer) =>
    answer.mutate({ requestId: request.requestId, incarnation: request.incarnation, outcome, ...(optionId ? { optionId } : {}) });
  const { allowOnce, allowSession, deny, allowOnceVariant, allowSessionVariant } = approvalQuickActions(request);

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
        {...pendingApprovalViewProps(request)}
        busy={answer.isPending}
        allowLabel="Allow once"
        allowVariant={allowOnceVariant}
        allowSessionVariant={allowSessionVariant}
        headerAction={
          <Button size="xs" variant="ghost" onClick={openInbox}>
            Open inbox
          </Button>
        }
        onAllow={allowOnce ? () => respond(allowOnce) : undefined}
        onAllowSession={allowSession ? () => respond(allowSession) : undefined}
        onDeny={deny ? () => respond(deny) : undefined}
      />
      {answer.error ? <p className="m-0 text-small text-status-danger">{answer.error.message}</p> : null}
    </div>
  );
}
