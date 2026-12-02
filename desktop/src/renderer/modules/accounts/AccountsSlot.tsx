import { CircleUser } from "lucide-react";
import { Badge, PanelCard, SlotContainer } from "../../../kit";
import { type SlotProps, useSlotChrome } from "../../slot";

function AccountsBody() {
  const providers = [
    { name: "Anthropic Claude", account: "syuro@fugue.dev", status: "Active", kind: "success" as const, quota: "84% weekly remaining" },
    { name: "OpenAI Codex", account: "work-org", status: "Active", kind: "success" as const, quota: "91% window remaining" },
    { name: "Google Gemini", account: "personal", status: "Ready", kind: "info" as const, quota: "High capacity" },
  ];
  return (
    <div className="flex flex-col gap-3">
      {providers.map((p) => (
        <PanelCard key={p.name}>
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-3">
              <CircleUser className="size-[var(--icon-lg)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              <div className="flex flex-col">
                <span className="text-label text-fg">{p.name}</span>
                <span className="text-small text-fg-muted">
                  {p.account} · {p.quota}
                </span>
              </div>
            </div>
            <Badge variant="status" status={p.kind}>
              {p.status}
            </Badge>
          </div>
        </PanelCard>
      ))}
    </div>
  );
}

export function AccountsSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  return (
    <SlotContainer chrome={chrome} layout="full">
      <AccountsBody />
    </SlotContainer>
  );
}
