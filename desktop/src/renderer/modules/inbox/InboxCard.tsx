import { ExternalLink, MessageSquareWarning, ShieldAlert } from "lucide-react";
import { useEffect, useId, useState } from "react";
import {
  ApprovalCard,
  ApprovalDetailView,
  Banner,
  Button,
  cn,
  Questionnaire,
  QuestionnaireActions,
  QuestionnaireChoice,
  QuestionnaireChoiceDescription,
  QuestionnaireChoices,
  QuestionnaireError,
  QuestionnaireInput,
  QuestionnaireItem,
  QuestionnaireNext,
  QuestionnairePrevious,
  QuestionnaireProgress,
  QuestionnaireSkip,
  QuestionnaireSubmit,
  QuestionnaireTitle,
  Textarea,
} from "../../../kit";
import {
  type AnswerInteractionInput,
  type InteractionOptionVM,
  type PendingInteractionVM,
  relayedCardPreview,
  resolveConfirmActions,
  type SecretMetaVM,
  type SessionSummaryVM,
  workerLabel,
} from "../../data";
import { InboxSecretQuestion } from "./InboxSecretQuestion";
import {
  buildQuestionAnswers,
  type CardFailureState,
  canSubmitQuestions,
  cardTitleFor,
  clearSecretDrafts,
  confirmButtonVariants,
  createEmptyQuestionDraft,
  createInitialQuestionDrafts,
  denyNoteError,
  type QuestionDraft,
  questionTextError,
  resolveQuestionCancelAction,
  riskStatusOf,
} from "./inboxHelpers";

export interface InboxCardProps {
  readonly item: PendingInteractionVM;
  readonly session?: SessionSummaryVM;
  readonly secrets: readonly SecretMetaVM[];
  readonly vaultUnlocked: boolean;
  readonly selected?: boolean;
  readonly busy?: boolean;
  readonly failure?: CardFailureState;
  readonly onSelect: () => void;
  readonly onOpenSession: () => void;
  readonly onSubmit: (input: AnswerInteractionInput, usedManualSecret: boolean) => void;
}

export function InboxCard({
  item,
  session,
  secrets,
  vaultUnlocked,
  selected = false,
  busy = false,
  failure,
  onSelect,
  onOpenSession,
  onSubmit,
}: InboxCardProps) {
  const radioBaseId = useId();
  const [selectedOptionId, setSelectedOptionId] = useState("");
  const [denyNote, setDenyNote] = useState("");
  const [drafts, setDrafts] = useState<readonly QuestionDraft[]>(() => createInitialQuestionDrafts(item.questions));

  useEffect(() => {
    setDrafts((prev) => (prev.length === item.questions.length ? prev : createInitialQuestionDrafts(item.questions)));
  }, [item.questions]);

  const workspaceId = session?.workspaceId ?? "";
  const sourceLabel = session?.model ? `${session.vendor} · ${session.model} (${item.sessionId})` : `session ${item.sessionId}`;
  const noteErr = denyNoteError(denyNote);

  const updateDraft = (index: number, next: QuestionDraft) => {
    setDrafts((prev) => {
      const copy = prev.length === item.questions.length ? [...prev] : [...createInitialQuestionDrafts(item.questions)];
      copy[index] = next;
      return copy;
    });
  };

  const submitQuestionAnswer = () => {
    const { answers, usedManualSecret } = buildQuestionAnswers(item, drafts, workspaceId);
    if (usedManualSecret) {
      setDrafts((prev) => clearSecretDrafts(prev));
    }
    onSubmit(
      {
        requestId: item.requestId,
        incarnation: item.incarnation,
        outcome: "answered",
        answers,
      },
      usedManualSecret,
    );
  };

  const handleRetry = () => {
    if (!failure) return;
    if (failure.retryInput) {
      onSubmit(failure.retryInput, false);
      return;
    }
    if (failure.requiresSecretReentry && item.kind === "question" && canSubmitQuestions(item, drafts)) {
      submitQuestionAnswer();
    }
  };

  const canRetry = Boolean(failure?.retryInput || (failure?.requiresSecretReentry && item.kind === "question" && canSubmitQuestions(item, drafts)));

  const renderOptions = (groupSuffix: string, options: readonly InteractionOptionVM[], current: string, onChoose: (id: string) => void) => {
    const groupName = `${radioBaseId}-${groupSuffix}`;
    return (
      <div data-part="inbox-options">
        <Questionnaire onSubmit={(event) => event.preventDefault()}>
          <QuestionnaireItem name={groupName} required disabled={busy}>
            <QuestionnaireTitle className="mb-xs text-caption text-fg-muted">Options</QuestionnaireTitle>
            <QuestionnaireChoices>
              {options.map((opt) => (
                <QuestionnaireChoice key={opt.id} value={opt.id} checked={current === opt.id} disabled={busy} onChange={() => onChoose(opt.id)}>
                  <span>{opt.label}</span>
                  {opt.description ? <QuestionnaireChoiceDescription>{opt.description}</QuestionnaireChoiceDescription> : null}
                </QuestionnaireChoice>
              ))}
            </QuestionnaireChoices>
          </QuestionnaireItem>
        </Questionnaire>
      </div>
    );
  };

  const hasSecretQuestion = item.kind === "question" && item.questions.some((q) => q.secret);
  const hasQuestionByteError =
    item.kind === "question" && item.questions.some((q, qi) => Boolean(questionTextError(q, drafts[qi] ?? createEmptyQuestionDraft())));

  const renderQuestionItemFields = (q: PendingInteractionVM["questions"][number], qi: number) => {
    const draft = drafts[qi] ?? createEmptyQuestionDraft();
    const qErr = questionTextError(q, draft);
    const qName = `${radioBaseId}-${q.questionId || String(qi)}`;
    return (
      <QuestionnaireItem key={q.questionId || String(qi)} name={qName} multiple={q.multiSelect} invalid={Boolean(qErr)} required disabled={busy}>
        <QuestionnaireTitle className="mb-xs text-label text-fg">
          {q.header ? <span className="mb-2xs block text-caption text-fg-muted">{q.header}</span> : null}
          {q.prompt}
        </QuestionnaireTitle>
        {q.options.length > 0 ? (
          <QuestionnaireChoices>
            {q.options.map((opt) => {
              const checked = q.multiSelect ? draft.multiOptionIds.includes(opt.id) : draft.singleOptionId === opt.id;
              return (
                <QuestionnaireChoice
                  key={opt.id}
                  value={opt.id}
                  checked={checked}
                  disabled={busy}
                  onChange={(event) => {
                    if (q.multiSelect) {
                      const nextIds = event.target.checked ? [...draft.multiOptionIds, opt.id] : draft.multiOptionIds.filter((id) => id !== opt.id);
                      updateDraft(qi, { ...draft, multiOptionIds: nextIds });
                    } else {
                      updateDraft(qi, { ...draft, singleOptionId: opt.id });
                    }
                  }}
                >
                  <span>{opt.label}</span>
                  {opt.description ? <QuestionnaireChoiceDescription>{opt.description}</QuestionnaireChoiceDescription> : null}
                </QuestionnaireChoice>
              );
            })}
          </QuestionnaireChoices>
        ) : null}
        {q.allowText || q.options.length === 0 ? (
          <QuestionnaireInput
            placeholder="Type your answer…"
            value={draft.text}
            onChange={(event) => updateDraft(qi, { ...draft, text: event.target.value })}
            disabled={busy}
          />
        ) : null}
        <QuestionnaireError>{qErr ?? (q.options.length > 0 ? "Choose an answer to continue." : "Enter an answer to continue.")}</QuestionnaireError>
      </QuestionnaireItem>
    );
  };

  const preview = item.detail ? relayedCardPreview(item.detail, "") : undefined;
  const hasPreview = preview?.fullInput !== undefined;

  const renderBody = () => (
    <div className="flex min-w-0 flex-col gap-md">
      {item.body ? <p className="m-0 whitespace-pre-wrap break-words text-body text-fg">{item.body}</p> : null}

      {item.detail && !hasPreview ? (
        <div data-part="inbox-detail" className="flex flex-col gap-xs">
          <span className="text-caption text-fg-muted">Full detail</span>
          <ApprovalDetailView detail={item.detail} />
        </div>
      ) : null}

      {item.grantScopeLabel ? <p className="m-0 text-small text-fg-muted">Session scope: {item.grantScopeLabel}</p> : null}

      {item.kind === "select" ? renderOptions("select", item.options, selectedOptionId, setSelectedOptionId) : null}

      {item.kind === "confirm" && item.options.length > 0 ? renderOptions("confirm", item.options, selectedOptionId, setSelectedOptionId) : null}

      {item.kind === "confirm" ? (
        <div className="flex flex-col gap-xs">
          <label htmlFor={`${radioBaseId}-deny-note`} className="text-label text-fg">
            Deny note (optional)
          </label>
          <Textarea
            id={`${radioBaseId}-deny-note`}
            placeholder="Optional reason sent on Deny"
            value={denyNote}
            onChange={(event) => setDenyNote(event.target.value)}
            aria-invalid={noteErr ? true : undefined}
            rows={1}
            disabled={busy}
            className="min-h-0 bg-fill-soft px-lg py-md text-body"
          />
          {noteErr ? <p className="m-0 text-small text-status-danger">{noteErr}</p> : null}
        </div>
      ) : null}

      {item.kind === "question" && !hasSecretQuestion ? (
        <div data-part="inbox-question">
          <Questionnaire
            onSubmit={(event) => {
              event.preventDefault();
              if (!busy && canSubmitQuestions(item, drafts)) submitQuestionAnswer();
            }}
          >
            {item.questions.length > 1 ? <QuestionnaireProgress /> : null}
            {item.questions.map((q, qi) => renderQuestionItemFields(q, qi))}
            <QuestionnaireActions className="flex flex-wrap items-center justify-end gap-sm pt-xxs">
              <QuestionnairePrevious size="sm" disabled={busy} className="mr-auto" />
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => {
                  setDrafts((prev) => clearSecretDrafts(prev));
                  const cancel = resolveQuestionCancelAction(item);
                  onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: cancel.outcome }, false);
                }}
              >
                {resolveQuestionCancelAction(item).label}
              </Button>
              <QuestionnaireSkip size="sm" disabled={busy} />
              <QuestionnaireNext size="sm" disabled={busy} />
              <QuestionnaireSubmit size="sm" className="min-h-[var(--control-sm)] px-lg text-label" disabled={busy || hasQuestionByteError}>
                Submit answer
              </QuestionnaireSubmit>
            </QuestionnaireActions>
          </Questionnaire>
        </div>
      ) : null}

      {item.kind === "question" && hasSecretQuestion ? (
        <div className="flex flex-col gap-md">
          {item.questions.map((q, qi) => {
            const draft = drafts[qi] ?? createEmptyQuestionDraft();
            if (q.secret) {
              return (
                <div key={q.questionId || String(qi)} data-part="inbox-question" className="flex flex-col gap-sm">
                  <p className="m-0 whitespace-pre-wrap break-words text-label text-fg">
                    {q.header ? <span className="mb-2xs block text-caption text-fg-muted">{q.header}</span> : null}
                    {q.prompt}
                  </p>
                  <InboxSecretQuestion
                    question={q}
                    draft={draft}
                    secrets={secrets}
                    workspaceId={workspaceId}
                    vaultUnlocked={vaultUnlocked}
                    busy={busy}
                    requiresSecretReentry={failure?.requiresSecretReentry}
                    onChange={(next) => updateDraft(qi, next)}
                  />
                </div>
              );
            }
            return (
              <div key={q.questionId || String(qi)} data-part="inbox-question">
                <Questionnaire onSubmit={(event) => event.preventDefault()}>{renderQuestionItemFields(q, qi)}</Questionnaire>
              </div>
            );
          })}
        </div>
      ) : null}
    </div>
  );

  const renderFooter = () => {
    if (item.kind === "select") {
      return (
        <div data-part="inbox-actions" className="flex flex-wrap items-center justify-end gap-sm pt-xxs">
          <Button
            size="sm"
            variant="danger"
            disabled={busy}
            onClick={() => onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: "denied" }, false)}
          >
            Deny
          </Button>
          <Button
            size="sm"
            variant="primary"
            busy={busy}
            disabled={selectedOptionId === ""}
            onClick={() => onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: "allowed_once", optionId: selectedOptionId }, false)}
          >
            Choose option
          </Button>
        </div>
      );
    }

    if (item.kind === "question") {
      const cancel = resolveQuestionCancelAction(item);
      const canSubmit = canSubmitQuestions(item, drafts);
      return (
        <div data-part="inbox-actions" className="flex flex-wrap items-center justify-end gap-sm pt-xxs">
          <Button
            size="sm"
            variant="secondary"
            disabled={busy}
            onClick={() => {
              setDrafts((prev) => clearSecretDrafts(prev));
              onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: cancel.outcome }, false);
            }}
          >
            {cancel.label}
          </Button>
          {hasSecretQuestion ? (
            <Button size="sm" variant="primary" busy={busy} disabled={!canSubmit} onClick={submitQuestionAnswer}>
              Submit answer
            </Button>
          ) : null}
        </div>
      );
    }

    const { usesOptionConfirm, offerAllowOnce, offerAllowSession } = resolveConfirmActions(item);
    const variants = confirmButtonVariants(item);
    return (
      <div data-part="inbox-actions" className="flex flex-wrap items-center justify-end gap-sm pt-xxs">
        <Button
          size="sm"
          variant="danger"
          disabled={busy || Boolean(noteErr)}
          onClick={() => onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: "denied", text: denyNote }, false)}
        >
          Deny
        </Button>
        {usesOptionConfirm ? (
          <Button
            size="sm"
            variant="primary"
            busy={busy}
            disabled={selectedOptionId === ""}
            onClick={() => onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: "answered", optionId: selectedOptionId }, false)}
          >
            Confirm choice
          </Button>
        ) : (
          <>
            {offerAllowOnce ? (
              <Button
                size="sm"
                variant={variants.allowOnce}
                busy={busy}
                onClick={() => onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: "allowed_once" }, false)}
              >
                Allow once
              </Button>
            ) : null}
            {offerAllowSession ? (
              <Button
                size="sm"
                variant={variants.allowSession}
                busy={busy}
                onClick={() => onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: "allowed_session" }, false)}
              >
                Allow for session
              </Button>
            ) : null}
          </>
        )}
      </div>
    );
  };

  const riskStatus = item.risk ? riskStatusOf(item.risk) : undefined;
  const headerIcon =
    item.kind === "question" ? (
      <MessageSquareWarning className="size-[var(--icon-md)] shrink-0 text-status-info" strokeWidth={1.5} aria-hidden />
    ) : (
      <ShieldAlert
        className={cn("size-[var(--icon-md)] shrink-0", riskStatus === "danger" ? "text-status-danger" : "text-status-warning")}
        strokeWidth={1.5}
        aria-hidden
      />
    );

  return (
    <ApprovalCard
      dataPart="inbox-card"
      onActivate={onSelect}
      title={cardTitleFor(item)}
      headerIcon={headerIcon}
      toolName={item.tool}
      worker={workerLabel(item.workerId)}
      kindLabel={item.kind}
      originLabel={item.kind === "question" ? "Model output" : undefined}
      riskLabel={item.risk || undefined}
      riskStatus={riskStatus}
      envTag={item.envTag || undefined}
      subtitle={
        <span>
          {sourceLabel} · request {item.requestId}
        </span>
      }
      headerAction={
        <Button size="xs" variant="ghost" icon={<ExternalLink className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />} onClick={onOpenSession}>
          Open session
        </Button>
      }
      summary={item.summary}
      commandPreview={hasPreview ? preview?.commandPreview : undefined}
      fullInput={preview?.fullInput}
      hiddenFieldCount={preview?.hiddenFieldCount}
      language={preview?.language}
      body={renderBody()}
      errorBanner={
        failure ? (
          <Banner
            kind="danger"
            title="Could not submit response"
            message={failure.message}
            actionLabel={canRetry ? "Retry" : undefined}
            onAction={canRetry ? handleRetry : undefined}
          />
        ) : undefined
      }
      footer={item.kind === "question" && !hasSecretQuestion ? undefined : renderFooter()}
      selected={selected}
      busy={busy}
    />
  );
}
