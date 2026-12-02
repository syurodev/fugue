import { KeyRound } from "lucide-react";
import { Badge, PanelCard, SlotContainer } from "../../../kit";
import { type SlotProps, useSlotChrome } from "../../slot";

function VaultBody() {
  return (
    <div className="flex flex-col gap-5">
      <PanelCard>
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-3">
            <KeyRound className="size-[var(--icon-md)] text-status-success" strokeWidth={1.5} aria-hidden />
            <div className="flex flex-col">
              <span className="text-label text-fg">Host Vault Unlocked</span>
              <span className="text-small text-fg-muted">Scoped credentials stay in the local host daemon</span>
            </div>
          </div>
          <Badge variant="status" status="success">
            Unlocked
          </Badge>
        </div>
      </PanelCard>

      <PanelCard title="Stored secrets (2)">
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between py-1 text-small text-fg-muted">
            <span className="font-mono text-code-small text-fg">ANTHROPIC_API_KEY</span>
            <Badge code>scoped · dev</Badge>
          </div>
          <div className="flex items-center justify-between py-1 text-small text-fg-muted">
            <span className="font-mono text-code-small text-fg">GITHUB_TOKEN</span>
            <Badge code>scoped · all</Badge>
          </div>
        </div>
      </PanelCard>
    </div>
  );
}

export function VaultSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  return (
    <SlotContainer chrome={chrome} layout="full">
      <VaultBody />
    </SlotContainer>
  );
}
