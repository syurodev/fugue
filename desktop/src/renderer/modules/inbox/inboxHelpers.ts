import type { StatusKind } from "../../../kit";
import type {
  AnswerFailureKind,
  AnswerInteractionError,
  AnswerInteractionInput,
  InboxResourceError,
  InteractionQuestionAnswerInput,
  InteractionQuestionVM,
  PendingInteractionVM,
  SessionSummaryVM,
} from "../../data";

export const TEAM_PROPOSAL_TOOL = "fugue_team_propose";

export const DENY_NOTE_MAX_BYTES = 4 * 1024;
export const ANSWER_TEXT_MAX_BYTES = 16 * 1024;
export const SECRET_VALUE_MAX_BYTES = 64 * 1024;

const utf8Encoder = new TextEncoder();

export function utf8ByteLength(text: string): number {
  return utf8Encoder.encode(text).byteLength;
}

export function interactionPinKey(item: Pick<PendingInteractionVM, "incarnation" | "requestId">): string {
  return `${item.incarnation}/${item.requestId}`;
}

export function isTeamProposalRequest(item: Pick<PendingInteractionVM, "tool" | "kind">): boolean {
  return item.tool === TEAM_PROPOSAL_TOOL && item.kind === "question";
}

export function riskStatusOf(risk: string): StatusKind {
  const lower = risk.toLowerCase();
  if (lower === "read" || lower === "low") return "info";
  if (lower === "destructive" || lower === "high") return "danger";
  return "warning";
}

export function cardTitleFor(item: PendingInteractionVM): string {
  if (item.kind === "question") return "Agent question";
  if (item.kind === "select") return "Selection required";
  return "Approval required";
}

export function sessionPaneInputFor(item: PendingInteractionVM, session?: SessionSummaryVM) {
  const title = session?.model ? `${session.vendor} · ${session.model}` : `Session ${item.sessionId}`;
  return {
    kind: "session" as const,
    title,
    subtitle: session?.workspaceId || undefined,
    sessionId: item.sessionId,
    workspaceId: session?.workspaceId || undefined,
  };
}

export interface QuestionDraft {
  readonly singleOptionId: string;
  readonly multiOptionIds: readonly string[];
  readonly text: string;
  readonly secretMode: "enter" | "pick";
  readonly secretText: string;
  readonly saveSecret: boolean;
  readonly saveSecretName: string;
  readonly saveScopeKind: "global" | "workspace";
  readonly selectedSecretId: string;
}

export function createEmptyQuestionDraft(): QuestionDraft {
  return {
    singleOptionId: "",
    multiOptionIds: [],
    text: "",
    secretMode: "enter",
    secretText: "",
    saveSecret: false,
    saveSecretName: "",
    saveScopeKind: "global",
    selectedSecretId: "",
  };
}

export function createInitialQuestionDrafts(questions: readonly InteractionQuestionVM[]): readonly QuestionDraft[] {
  return questions.map(() => createEmptyQuestionDraft());
}

export function clearSecretDrafts(drafts: readonly QuestionDraft[]): readonly QuestionDraft[] {
  return drafts.map((d) => (d.secretText === "" ? d : { ...d, secretText: "" }));
}

export function questionTextError(question: InteractionQuestionVM, draft: QuestionDraft): string | undefined {
  if (question.secret) {
    if (draft.secretMode === "enter" && draft.secretText !== "" && utf8ByteLength(draft.secretText) > SECRET_VALUE_MAX_BYTES) {
      return `Secret exceeds the ${SECRET_VALUE_MAX_BYTES / 1024} KiB limit.`;
    }
    return undefined;
  }
  if (draft.text !== "" && utf8ByteLength(draft.text) > ANSWER_TEXT_MAX_BYTES) {
    return `Answer exceeds the ${ANSWER_TEXT_MAX_BYTES / 1024} KiB limit.`;
  }
  return undefined;
}

export function denyNoteError(note: string): string | undefined {
  if (note !== "" && utf8ByteLength(note) > DENY_NOTE_MAX_BYTES) {
    return `Deny note exceeds the ${DENY_NOTE_MAX_BYTES / 1024} KiB limit.`;
  }
  return undefined;
}

export function canSubmitOneQuestion(question: InteractionQuestionVM, draft: QuestionDraft | undefined): boolean {
  if (!draft) return false;
  if (questionTextError(question, draft)) return false;
  if (question.secret) {
    if (draft.secretMode === "pick") return draft.selectedSecretId !== "";
    return draft.secretText !== "" && (!draft.saveSecret || draft.saveSecretName.trim() !== "");
  }
  if (draft.text !== "") return true;
  if (!question.multiSelect) return draft.singleOptionId !== "";
  return draft.multiOptionIds.length > 0;
}

export function canSubmitQuestions(item: PendingInteractionVM, drafts: readonly QuestionDraft[]): boolean {
  if (item.questions.length === 0 || drafts.length < item.questions.length) return false;
  return item.questions.every((q, idx) => canSubmitOneQuestion(q, drafts[idx]));
}

export function buildQuestionAnswers(
  item: PendingInteractionVM,
  drafts: readonly QuestionDraft[],
  workspaceId: string,
): { readonly answers: readonly InteractionQuestionAnswerInput[]; readonly usedManualSecret: boolean } {
  let usedManualSecret = false;
  const answers: InteractionQuestionAnswerInput[] = item.questions.map((q, idx) => {
    const draft = drafts[idx] ?? createEmptyQuestionDraft();
    if (q.secret) {
      if (draft.secretMode === "pick") {
        return { questionId: q.questionId, secretId: draft.selectedSecretId };
      }
      usedManualSecret = true;
      const secretValue = utf8Encoder.encode(draft.secretText);
      const saveSecretName = draft.saveSecret ? draft.saveSecretName.trim() : "";
      const useWorkspaceScope = draft.saveSecret && draft.saveScopeKind === "workspace" && workspaceId !== "";
      return {
        questionId: q.questionId,
        secretValue,
        saveSecretName: saveSecretName || undefined,
        saveScopeKind: saveSecretName ? (useWorkspaceScope ? "workspace" : "global") : undefined,
        saveScopeId: saveSecretName && useWorkspaceScope ? workspaceId : undefined,
      };
    }

    const optionIds = q.multiSelect
      ? q.options.filter((o) => draft.multiOptionIds.includes(o.id)).map((o) => o.id)
      : draft.singleOptionId !== ""
        ? [draft.singleOptionId]
        : [];
    return {
      questionId: q.questionId,
      optionIds,
      text: draft.text,
    };
  });
  return { answers, usedManualSecret };
}

export function resolveQuestionCancelAction(item: PendingInteractionVM): { readonly label: string; readonly outcome: string } {
  if (!item.offeredOutcomes.includes("cancelled") && item.offeredOutcomes.includes("denied")) {
    return { label: "Deny", outcome: "denied" };
  }
  return { label: "Cancel", outcome: "cancelled" };
}

export function resolveConfirmActions(item: PendingInteractionVM): {
  readonly usesOptionConfirm: boolean;
  readonly offerAllowOnce: boolean;
  readonly offerAllowSession: boolean;
} {
  const usesOptionConfirm = item.options.length > 0 && item.offeredOutcomes.includes("answered");
  const offerAllowOnce = !usesOptionConfirm && item.offeredOutcomes.includes("allowed_once");
  const offerAllowSession = !usesOptionConfirm && item.offeredOutcomes.includes("allowed_session");
  return { usesOptionConfirm, offerAllowOnce, offerAllowSession };
}

/** The option a relayed vendor approval offers for "allow" (host `approveOptionAllow`). */
export const RELAYED_ALLOW_OPTION_ID = "allow";

/**
 * The one-click answers of a confirm shown as a card (the transcript's): the
 * outcomes the Inbox's buttons send, without the option picker. A relayed
 * confirm allows by answering with its allow option; a native one allows with
 * the outcome it offers.
 */
export function resolveCardConfirmAnswers(item: PendingInteractionVM): {
  readonly allow: { readonly outcome: string; readonly optionId?: string } | null;
  readonly allowSession: boolean;
  readonly deny: boolean;
} {
  const { usesOptionConfirm, offerAllowOnce, offerAllowSession } = resolveConfirmActions(item);
  let allow: { readonly outcome: string; readonly optionId?: string } | null = null;
  if (usesOptionConfirm) {
    if (item.options.some((o) => o.id === RELAYED_ALLOW_OPTION_ID)) allow = { outcome: "answered", optionId: RELAYED_ALLOW_OPTION_ID };
  } else if (offerAllowOnce) {
    allow = { outcome: "allowed_once" };
  }
  return { allow, allowSession: offerAllowSession, deny: item.offeredOutcomes.includes("denied") };
}

export interface InboxSlotNotice {
  readonly kind: "info" | "warning";
  readonly message: string;
}

export function dismissalNoticeForError(kind: Exclude<AnswerFailureKind, "failed">): InboxSlotNotice {
  switch (kind) {
    case "already_answered":
      return { kind: "info", message: "This request was already answered elsewhere." };
    case "expired":
      return { kind: "warning", message: "This request is no longer pending." };
    case "stale_incarnation":
      return { kind: "warning", message: "Host restarted; refreshing pending requests." };
  }
}

export function formatAnswerErrorMessage(error: AnswerInteractionError): string {
  return error.message || "Could not submit response.";
}

/**
 * Maps a typed host RPC failure (`InboxResourceError`) to user-facing copy by
 * public error code / Connect error kind, never inspecting raw error messages.
 */
export function formatResourceErrorMessage(error: InboxResourceError, resourceLabel: string): string {
  switch (error.publicCode) {
    case "vault.locked":
      return `${resourceLabel}: Vault is locked. Unlock the vault and retry.`;
    case "auth.unauthorized":
      return `${resourceLabel}: Authorization required by host.`;
    case "host.unavailable":
      return `${resourceLabel}: Host connection is unavailable.`;
    case "rpc.unimplemented":
      return `${resourceLabel}: Host build does not expose this endpoint.`;
  }
  switch (error.kind) {
    case "permission_denied":
      return error.publicCode ? `${resourceLabel}: Permission denied (${error.publicCode}).` : `${resourceLabel}: Permission denied by host.`;
    case "unavailable":
      return error.publicCode ? `${resourceLabel}: Host unavailable (${error.publicCode}).` : `${resourceLabel}: Host connection is unavailable.`;
    case "unimplemented":
      return error.publicCode ? `${resourceLabel}: Endpoint unimplemented (${error.publicCode}).` : `${resourceLabel}: Host does not implement this endpoint.`;
    case "failed":
      return error.publicCode ? `${resourceLabel}: Host request failed (${error.publicCode}).` : `${resourceLabel}: Host request failed.`;
  }
}

export interface CardFailureState {
  readonly message: string;
  readonly retryInput: AnswerInteractionInput | null;
  readonly requiresSecretReentry: boolean;
}
