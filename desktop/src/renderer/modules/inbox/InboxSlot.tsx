import { Inbox } from "lucide-react";
import { useEffect, useState } from "react";
import { Banner, SlotContainer } from "../../../kit";
import {
  type AnswerInteractionError,
  type AnswerInteractionInput,
  type InboxResourceError,
  type PendingInteractionVM,
  toInboxResourceError,
  useAnswerInteraction,
  useInboxSecrets,
  useInboxSessions,
  useInboxVaultStatus,
  useInvalidateInboxSecrets,
  usePendingInteractions,
} from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome, useSlotShortcut } from "../../slot";
import { InboxList } from "./InboxList";
import {
  type CardFailureState,
  dismissalNoticeForError,
  formatAnswerErrorMessage,
  formatResourceErrorMessage,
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

function pickResourceFailure(
  secrets: { readonly error: InboxResourceError | null; readonly refetch: () => void },
  vault: { readonly error: InboxResourceError | null; readonly refetch: () => void },
  sessions: { readonly error: InboxResourceError | null; readonly refetch: () => void },
): { readonly label: string; readonly error: InboxResourceError; readonly refetch: () => void } | null {
  if (secrets.error) return { label: "Secret store", error: secrets.error, refetch: secrets.refetch };
  if (vault.error) return { label: "Vault status", error: vault.error, refetch: vault.refetch };
  if (sessions.error) return { label: "Sessions", error: sessions.error, refetch: sessions.refetch };
  return null;
}

export function InboxSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const { items, isLoading, error, refetch } = usePendingInteractions();
  const answerMutation = useAnswerInteraction();
  const secretsQuery = useInboxSecrets();
  const vaultQuery = useInboxVaultStatus();
  const sessionsQuery = useInboxSessions();
  const invalidateSecrets = useInvalidateInboxSecrets();

  const { secrets } = secretsQuery;
  const { status: vaultStatus } = vaultQuery;
  const { sessionsById } = sessionsQuery;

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

  const resourceFailure = pickResourceFailure(secretsQuery, vaultQuery, sessionsQuery);
  const pendingErrorMessage = error ? formatResourceErrorMessage(toInboxResourceError(error), "Pending approvals") : null;

  const bannerNode =
    notice || resourceFailure ? (
      <div className="flex flex-col gap-xs">
        {notice ? <Banner kind={notice.kind} message={notice.message} dismissible onDismiss={() => setNotice(null)} /> : null}
        {resourceFailure ? (
          <Banner
            kind={resourceFailure.error.kind === "permission_denied" ? "warning" : "danger"}
            message={formatResourceErrorMessage(resourceFailure.error, resourceFailure.label)}
            actionLabel="Retry"
            onAction={resourceFailure.refetch}
          />
        ) : null}
      </div>
    ) : undefined;

  return (
    <SlotContainer
      chrome={chrome}
      layout="full"
      scroll="virtual"
      banner={bannerNode}
      loading={isLoading}
      error={pendingErrorMessage}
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
