import type { ApprovalRisk } from "../../../../../kit";
import { type PendingInteractionVM, type RelayedCardPreview, relayedCardPreview } from "../../../../data";

const RISK: Readonly<Record<string, ApprovalRisk>> = { read: "low", write: "medium", destructive: "high", external: "high" };

export interface PendingApprovalViewProps extends RelayedCardPreview {
  readonly toolName: string;
  readonly summary: string;
  /** Undefined when the request names no known risk: nothing is guessed for a vendor's own tool. */
  readonly risk: ApprovalRisk | undefined;
}

export function pendingApprovalViewProps(request: PendingInteractionVM): PendingApprovalViewProps {
  return {
    toolName: request.tool,
    summary: request.summary,
    risk: RISK[request.risk],
    ...relayedCardPreview(request.detail, request.body),
  };
}
