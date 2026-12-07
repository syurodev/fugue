import type { ApprovalRisk } from "../../../../../kit";
import {
  isHighRiskConfirm,
  type PendingInteractionVM,
  type RelayedCardPreview,
  relayedCardPreview,
  resolveCardConfirmAnswers,
  type WorkerLabel,
  workerLabel,
} from "../../../../data";

const RISK: Readonly<Record<string, ApprovalRisk>> = { read: "low", write: "medium", destructive: "high", external: "high" };

export interface PendingApprovalViewProps extends RelayedCardPreview {
  readonly toolName: string;
  readonly worker: WorkerLabel | undefined;
  readonly summary: string;
  /** Undefined when the request names no known risk: nothing is guessed for a vendor's own tool. */
  readonly risk: ApprovalRisk | undefined;
}

export function pendingApprovalViewProps(request: PendingInteractionVM): PendingApprovalViewProps {
  return {
    toolName: request.tool,
    worker: workerLabel(request.workerId),
    summary: request.summary,
    risk: RISK[request.risk],
    ...relayedCardPreview(request.detail, request.body),
  };
}

export interface ApprovalAnswer {
  readonly outcome: string;
  readonly optionId?: string;
}

/** The one-click answers the transcript card sends, and how loud each button is (FUG-199, FUG-201). */
export interface ApprovalQuickActions {
  readonly allowOnce: ApprovalAnswer | undefined;
  readonly allowSession: ApprovalAnswer | undefined;
  readonly deny: ApprovalAnswer | undefined;
  readonly allowOnceVariant: "primary" | "secondary";
  /** Never `primary` on a risky request: the widest grant is not the loud default there. */
  readonly allowSessionVariant: "bordered" | "primary";
}

export function approvalQuickActions(request: PendingInteractionVM): ApprovalQuickActions {
  const answers = resolveCardConfirmAnswers(request);
  // The card's own "high risk" pill (destructive, external) and the Inbox's rule (danger risk, any env but dev) both count.
  const risky = RISK[request.risk] === "high" || isHighRiskConfirm(request);
  const allowSession = answers.allowSession ? { outcome: "allowed_session" } : undefined;
  return {
    allowOnce: answers.allow ?? undefined,
    allowSession,
    deny: answers.deny ? { outcome: "denied" } : undefined,
    // Allow once is the loud action unless a session grant stands beside it on a calm request.
    allowOnceVariant: risky || allowSession !== undefined ? "secondary" : "primary",
    allowSessionVariant: risky ? "bordered" : "primary",
  };
}
