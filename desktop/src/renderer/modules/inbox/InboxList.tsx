import { VirtualList } from "../../../kit";
import type { AnswerInteractionInput, PendingInteractionVM, SecretMetaVM, SessionSummaryVM } from "../../data";
import { InboxCard } from "./InboxCard";
import { InboxProposalRow } from "./InboxProposalRow";
import { type CardFailureState, interactionPinKey, isTeamProposalRequest } from "./inboxHelpers";

export interface InboxListProps {
  readonly items: readonly PendingInteractionVM[];
  readonly selectedKey: string;
  readonly busyKey: string | null;
  readonly failuresByKey: Readonly<Record<string, CardFailureState>>;
  readonly sessionsById: Readonly<Record<string, SessionSummaryVM>>;
  readonly secrets: readonly SecretMetaVM[];
  readonly vaultUnlocked: boolean;
  readonly onSelect: (key: string) => void;
  readonly onOpenSession: (item: PendingInteractionVM) => void;
  readonly onSubmit: (item: PendingInteractionVM, input: AnswerInteractionInput, usedManualSecret: boolean) => void;
}

export function InboxList({
  items,
  selectedKey,
  busyKey,
  failuresByKey,
  sessionsById,
  secrets,
  vaultUnlocked,
  onSelect,
  onOpenSession,
  onSubmit,
}: InboxListProps) {
  return (
    <ul data-part="inbox-list" data-testid="inbox-list" aria-label="Pending approvals" className="m-0 flex min-h-0 min-w-0 flex-1 list-none flex-col p-0">
      <VirtualList
        ariaLabel="Pending approvals viewport"
        items={items}
        getItemKey={(item) => interactionPinKey(item)}
        estimateSize={() => 220}
        layout="full"
        renderItem={(item) => {
          const key = interactionPinKey(item);
          const selected = key === selectedKey;
          const session = sessionsById[item.sessionId];
          return (
            <li data-part="inbox-row" aria-current={selected ? "true" : undefined}>
              {isTeamProposalRequest(item) ? (
                <InboxProposalRow
                  item={item}
                  session={session}
                  selected={selected}
                  busy={busyKey === key}
                  failure={failuresByKey[key]}
                  onSelect={() => onSelect(key)}
                  onOpenSession={() => onOpenSession(item)}
                  onSubmit={(input) => onSubmit(item, input, false)}
                />
              ) : (
                <InboxCard
                  item={item}
                  session={session}
                  secrets={secrets}
                  vaultUnlocked={vaultUnlocked}
                  selected={selected}
                  busy={busyKey === key}
                  failure={failuresByKey[key]}
                  onSelect={() => onSelect(key)}
                  onOpenSession={() => onOpenSession(item)}
                  onSubmit={(input, usedManualSecret) => onSubmit(item, input, usedManualSecret)}
                />
              )}
            </li>
          );
        }}
      />
    </ul>
  );
}
