import { Inbox } from "lucide-react";
import { useEffect, useState } from "react";
import { Banner, SlotContainer } from "../../../kit";
import {
  type AnswerInteractionError,
  type AnswerInteractionInput,
  type PendingInteractionVM,
  useAnswerInteraction,
  useInboxSecrets,
  useInboxSessions,
  useInboxVaultStatus,
  useInvalidateInboxSecrets,
  useOptionalHostData,
  usePendingInteractions,
} from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome, useSlotShortcut } from "../../slot";
import { InboxList } from "./InboxList";
import {
  type CardFailureState,
  dismissalNoticeForError,
  formatAnswerErrorMessage,
  type InboxSlotNotice,
  interactionPinKey,
  isTeamProposalRequest,
  resolveConfirmActions,
  resolveQuestionCancelAction,
  sessionPaneInputFor,
} from "./inboxHelpers";

const INBOX_EMPTY_PROPS = {
  icon: <Inbox className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
  title: "No pending approvals",
  description: "Approval requests and agent questions from sessions will appear here.",
} as const;

function InboxConnectedSlot() {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const { items, isLoading, error, refetch } = usePendingInteractions();
  const answerMutation = useAnswerInteraction();
  const { secrets } = useInboxSecrets();
  const { status: vaultStatus } = useInboxVaultStatus();
  const { sessionsById } = useInboxSessions();
  const invalidateSecrets = useInvalidateInboxSecrets();

  const [selectedKey, setSelectedKey] = useState("");
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [failuresByKey, setFailuresByKey] = useState<Readonly<Record<string, CardFailureState>>>({});
  const [notice, setNotice] = useState<InboxSlotNotice | null>(null);

  const activeItem = items.find((item) => interactionPinKey(item) === selectedKey) ?? items[0];
  const activeKey = activeItem ? interactionPinKey(activeItem) : "";

  useEffect(() => {
    if (activeKey !== selectedKey) {
      setSelectedKey(activeKey);
    }
  }, [activeKey, selectedKey]);

  const moveSelection = (delta: number) => {
    if (items.length === 0) return;
    const currentIdx = items.findIndex((item) => interactionPinKey(item) === activeKey);
    const baseIdx = Math.max(currentIdx, 0);
    const nextIdx = Math.max(0, Math.min(items.length - 1, baseIdx + delta));
    const nextItem = items[nextIdx];
    if (nextItem) setSelectedKey(interactionPinKey(nextItem));
  };

  const clearCardFailure = (key: string) => {
    setFailuresByKey((prev) => {
      if (!(key in prev)) return prev;
      const { [key]: _removed, ...rest } = prev;
      return rest;
    });
  };

  const handleSubmit = (item: PendingInteractionVM, input: AnswerInteractionInput, usedManualSecret: boolean) => {
    const key = interactionPinKey(item);
    if (busyKey === key) return;
    setBusyKey(key);
    setNotice(null);
    clearCardFailure(key);

    const savedSecret = Boolean(input.answers?.some((a) => Boolean(a.saveSecretName)));

    answerMutation.mutate(input, {
      onSuccess: () => {
        setBusyKey((curr) => (curr === key ? null : curr));
        clearCardFailure(key);
        if (savedSecret) invalidateSecrets();
      },
      onError: (err: AnswerInteractionError) => {
        setBusyKey((curr) => (curr === key ? null : curr));
        if (err.kind !== "failed") {
          clearCardFailure(key);
          setNotice(dismissalNoticeForError(err.kind));
          return;
        }
        setFailuresByKey((prev) => ({
          ...prev,
          [key]: {
            message: formatAnswerErrorMessage(err),
            retryInput: usedManualSecret ? null : input,
            requiresSecretReentry: usedManualSecret,
          },
        }));
      },
    });
  };

  const handleOpenSession = (item: PendingInteractionVM) => {
    actions.openInNewSlot(sessionPaneInputFor(item, sessionsById[item.sessionId]));
  };

  useSlotShortcut("j", () => moveSelection(1));
  useSlotShortcut("k", () => moveSelection(-1));

  useSlotShortcut("mod+shift+a", (event) => {
    if (!activeItem || busyKey === activeKey || isTeamProposalRequest(activeItem)) return;
    if (activeItem.kind !== "confirm") return;
    const { offerAllowOnce } = resolveConfirmActions(activeItem);
    if (!offerAllowOnce) return;
    event.preventDefault();
    handleSubmit(activeItem, { requestId: activeItem.requestId, incarnation: activeItem.incarnation, outcome: "allowed_once" }, false);
  });

  useSlotShortcut("mod+shift+x", (event) => {
    if (!activeItem || busyKey === activeKey || isTeamProposalRequest(activeItem)) return;
    event.preventDefault();
    if (activeItem.kind === "question") {
      const cancel = resolveQuestionCancelAction(activeItem);
      handleSubmit(activeItem, { requestId: activeItem.requestId, incarnation: activeItem.incarnation, outcome: cancel.outcome }, false);
      return;
    }
    handleSubmit(activeItem, { requestId: activeItem.requestId, incarnation: activeItem.incarnation, outcome: "denied" }, false);
  });

  const bannerNode = notice ? <Banner kind={notice.kind} message={notice.message} dismissible onDismiss={() => setNotice(null)} /> : undefined;

  return (
    <SlotContainer
      chrome={chrome}
      layout="full"
      scroll="virtual"
      banner={bannerNode}
      loading={isLoading}
      error={error?.message ?? null}
      onRetry={refetch}
      empty={items.length === 0}
      emptyProps={INBOX_EMPTY_PROPS}
    >
      <InboxList
        items={items}
        selectedKey={activeKey}
        busyKey={busyKey}
        failuresByKey={failuresByKey}
        sessionsById={sessionsById}
        secrets={secrets}
        vaultUnlocked={vaultStatus.unlocked}
        onSelect={setSelectedKey}
        onOpenSession={handleOpenSession}
        onSubmit={handleSubmit}
      />
    </SlotContainer>
  );
}

export function InboxSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  const hasHost = useOptionalHostData() !== null;
  if (!hasHost) {
    return <SlotContainer chrome={chrome} layout="full" scroll="virtual" empty emptyProps={INBOX_EMPTY_PROPS} />;
  }
  return <InboxConnectedSlot />;
}
