import { CheckCircle2 } from "lucide-react";
import { useState } from "react";
import { ApprovalCard, Badge, PanelCard, SlotContainer } from "../../../kit";
import { type SlotProps, useSlotChrome } from "../../slot";

interface ApprovalItem {
  readonly id: string;
  readonly sessionTitle: string;
  readonly command: string;
  readonly detail: string;
  readonly risk: "low" | "medium" | "high";
}

const APPROVALS: readonly ApprovalItem[] = [
  {
    id: "appr-1",
    sessionTitle: "Claude Sonnet · App Frame",
    command: "bunx playwright test e2e/app-frame.spec.ts",
    detail: "Run Playwright screenshot verification against local renderer bundle.",
    risk: "low",
  },
  {
    id: "appr-2",
    sessionTitle: "Gemini · Dark Tokens",
    command: "git push origin syurodev/fug-142-e1-app-frame",
    detail: "Push verified app frame commit to remote branch.",
    risk: "medium",
  },
];

function InboxBody({ approvals }: { readonly approvals: readonly ApprovalItem[] }) {
  const [decisions, setDecisions] = useState<Record<string, "approved" | "denied">>({});
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between">
        <span className="text-small text-fg-muted">Pending tool and git approvals</span>
        <Badge variant="status" status="warning">
          {approvals.filter((a) => !decisions[a.id]).length} awaiting
        </Badge>
      </div>

      {approvals.map((item) => {
        const decision = decisions[item.id];
        if (decision) {
          return (
            <PanelCard key={item.id}>
              <div className="flex items-center justify-between gap-3">
                <div className="flex items-center gap-2">
                  <CheckCircle2 className="size-[var(--icon-sm)] text-status-success" strokeWidth={1.5} aria-hidden />
                  <span className="text-body text-fg">{item.command}</span>
                </div>
                <Badge variant="status" status={decision === "approved" ? "success" : "danger"}>
                  {decision === "approved" ? "Approved" : "Denied"}
                </Badge>
              </div>
            </PanelCard>
          );
        }
        return (
          <ApprovalCard
            key={item.id}
            toolName={item.sessionTitle}
            summary={item.detail}
            commandPreview={item.command}
            risk={item.risk}
            onAllow={() => setDecisions((prev) => ({ ...prev, [item.id]: "approved" }))}
            onDeny={() => setDecisions((prev) => ({ ...prev, [item.id]: "denied" }))}
          />
        );
      })}
    </div>
  );
}

export function InboxSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  return (
    <SlotContainer chrome={chrome} layout="full">
      <InboxBody approvals={APPROVALS} />
    </SlotContainer>
  );
}
