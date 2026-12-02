import type { AnswerInteractionInput, PendingInteractionVM, SessionSummaryVM } from "../../data";
import type { CardFailureState } from "./inboxHelpers";
import { ProposalCard } from "./ProposalCard";

export interface InboxProposalRowProps {
  readonly item: PendingInteractionVM;
  readonly session?: SessionSummaryVM;
  readonly selected?: boolean;
  readonly busy?: boolean;
  readonly failure?: CardFailureState;
  readonly onSelect: () => void;
  readonly onOpenSession: () => void;
  readonly onSubmit: (input: AnswerInteractionInput) => void;
}

/** The inbox row of a `fugue_team_propose` request: the full proposal card (desktop-app §5.1). */
export function InboxProposalRow(props: InboxProposalRowProps) {
  return <ProposalCard {...props} />;
}
