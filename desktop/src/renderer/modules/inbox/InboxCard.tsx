import { ExternalLink, MessageSquareWarning, ShieldAlert } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { ApprovalCard, Banner, Button, Checkbox, cn, ScrollArea, TextArea } from "../../../kit";
import type { AnswerInteractionInput, InteractionOptionVM, PendingInteractionVM, SecretMetaVM, SessionSummaryVM } from "../../data";
import { InboxSecretQuestion } from "./InboxSecretQuestion";
import {
  buildQuestionAnswers,
  type CardFailureState,
  canSubmitQuestions,
  cardTitleFor,
  clearSecretDrafts,
  createEmptyQuestionDraft,
  createInitialQuestionDrafts,
  denyNoteError,
  type QuestionDraft,
  questionTextError,
  resolveConfirmActions,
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

function OptionRow({
  name,
  option,
  selected,
  disabled,
  onChoose,
}: {
  readonly name: string;
  readonly option: InteractionOptionVM;
  readonly selected: boolean;
  readonly disabled: boolean;
  readonly onChoose: () => void;
}) {
  return (
    <label
      className={cn(
        "kit-focus-ring flex w-full cursor-pointer items-start justify-between gap-md rounded-md border px-md py-sm text-left transition-colors focus-within:outline-[var(--focus-stroke)] focus-within:outline-offset-[var(--focus-offset)] focus-within:outline-focus-border",
        selected ? "border-border bg-selected-wash" : "border-border-subtle bg-canvas-bg hover:bg-hover-wash",
        disabled && "cursor-not-allowed opacity-[var(--opacity-disabled)]",
      )}
    >
      <input type="radio" name={name} checked={selected} disabled={disabled} onChange={onChoose} className="sr-only" />
      <span className="flex min-w-0 flex-1 flex-col gap-xxs">
        <span className="text-label text-fg">{option.label}</span>
        {option.description ? <span className="whitespace-pre-wrap break-words text-small text-fg-muted">{option.description}</span> : null}
      </span>
      <span
        aria-hidden
        className={cn(
          "mt-xxs inline-flex size-4 shrink-0 items-center justify-center rounded-full border",
          selected ? "border-action bg-action" : "border-border bg-transparent",
        )}
      >
        {selected ? <span className="size-1.5 rounded-full bg-action-fg" /> : null}
      </span>
    </label>
  );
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
      <fieldset data-part="inbox-options" className="m-0 flex flex-col gap-xs border-0 p-0">
        <legend className="mb-xs text-caption text-fg-muted">Options</legend>
        {options.map((opt) => (
          <OptionRow key={opt.id} name={groupName} option={opt} selected={current === opt.id} disabled={busy} onChoose={() => onChoose(opt.id)} />
        ))}
      </fieldset>
    );
  };

  const renderBody = () => (
    <div className="flex min-w-0 flex-col gap-md">
      {item.body ? <p className="m-0 whitespace-pre-wrap break-words text-body text-fg">{item.body}</p> : null}

      {item.detail ? (
        <div data-part="inbox-detail" className="flex flex-col gap-xs">
          <span className="text-caption text-fg-muted">Full detail</span>
          <ScrollArea orientation="both" className="max-h-48 rounded-md border border-border-subtle bg-surface-tinted p-md">
            <pre className="m-0 whitespace-pre-wrap break-words font-mono text-code-small text-fg">{item.detail}</pre>
          </ScrollArea>
        </div>
      ) : null}

      {item.grantScopeLabel ? <p className="m-0 text-small text-fg-muted">Session scope: {item.grantScopeLabel}</p> : null}

      {item.kind === "select" ? renderOptions("select", item.options, selectedOptionId, setSelectedOptionId) : null}

      {item.kind === "confirm" && item.options.length > 0 ? renderOptions("confirm", item.options, selectedOptionId, setSelectedOptionId) : null}

      {item.kind === "confirm" ? (
        <TextArea
          label="Deny note (optional)"
          placeholder="Optional reason sent on Deny"
          value={denyNote}
          onValueChange={setDenyNote}
          error={noteErr}
          rows={1}
          disabled={busy}
        />
      ) : null}

      {item.kind === "question" ? (
        <div className="flex flex-col gap-md">
          {item.questions.map((q, qi) => {
            const draft = drafts[qi] ?? createEmptyQuestionDraft();
            const qErr = questionTextError(q, draft);
            return (
              <div key={q.questionId || String(qi)} data-part="inbox-question" className="flex flex-col gap-sm">
                <p className="m-0 whitespace-pre-wrap break-words text-label text-fg">{q.prompt}</p>
                {q.secret ? (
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
                ) : (
                  <>
                    {q.options.length > 0
                      ? q.multiSelect
                        ? q.options.map((opt) => {
                            const checked = draft.multiOptionIds.includes(opt.id);
                            return (
                              <div key={opt.id} className="flex flex-col gap-xxs">
                                <Checkbox
                                  label={opt.label}
                                  checked={checked}
                                  disabled={busy}
                                  onCheckedChange={(nextChecked) => {
                                    const nextIds = nextChecked ? [...draft.multiOptionIds, opt.id] : draft.multiOptionIds.filter((id) => id !== opt.id);
                                    updateDraft(qi, { ...draft, multiOptionIds: nextIds });
                                  }}
                                />
                                {opt.description ? (
                                  <span className="pl-6 whitespace-pre-wrap break-words text-caption text-fg-muted">{opt.description}</span>
                                ) : null}
                              </div>
                            );
                          })
                        : renderOptions(`q-${qi}`, q.options, draft.singleOptionId, (id) => updateDraft(qi, { ...draft, singleOptionId: id }))
                      : null}
                    {q.allowText || q.options.length === 0 ? (
                      <TextArea
                        label="Answer"
                        placeholder="Type your answer…"
                        value={draft.text}
                        onValueChange={(text) => updateDraft(qi, { ...draft, text })}
                        error={qErr}
                        rows={2}
                        disabled={busy}
                      />
                    ) : null}
                  </>
                )}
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
          <Button size="sm" variant="primary" busy={busy} disabled={!canSubmit} onClick={submitQuestionAnswer}>
            Submit answer
          </Button>
        </div>
      );
    }

    const { usesOptionConfirm, offerAllowOnce, offerAllowSession } = resolveConfirmActions(item);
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
                variant="secondary"
                busy={busy}
                onClick={() => onSubmit({ requestId: item.requestId, incarnation: item.incarnation, outcome: "allowed_once" }, false)}
              >
                Allow once
              </Button>
            ) : null}
            {offerAllowSession ? (
              <Button
                size="sm"
                variant="primary"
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
      footer={renderFooter()}
      selected={selected}
      busy={busy}
    />
  );
}
