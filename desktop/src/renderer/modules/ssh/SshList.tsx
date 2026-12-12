// The left pane: every configuration the user can see, by scope, and the way to a new one (FUG-287).

import { Plus } from "lucide-react";
import { Badge, Button, cn, ScrollArea } from "../../../kit";
import { endpointOf, type SshConfigVM } from "../../data";
import { ServerText } from "./ServerText";

export interface SshListProps {
  readonly configs: readonly SshConfigVM[];
  readonly detailsWithheld: boolean;
  readonly selectedId: string | undefined;
  readonly creating: boolean;
  readonly onSelect: (id: string) => void;
  readonly onNew: () => void;
  readonly className?: string;
}

const byName = (a: SshConfigVM, b: SshConfigVM) => a.name.localeCompare(b.name);

function Row({
  config,
  selected,
  withheld,
  onSelect,
}: {
  readonly config: SshConfigVM;
  readonly selected: boolean;
  readonly withheld: boolean;
  readonly onSelect: () => void;
}) {
  return (
    <button
      type="button"
      data-part="ssh-row"
      data-config-id={config.id}
      aria-current={selected ? "true" : undefined}
      onClick={onSelect}
      className={cn(
        "kit-focus-ring flex w-full min-w-0 cursor-pointer flex-col gap-xxs rounded-md px-lg py-sm text-left transition-colors duration-[var(--duration-snappy)]",
        selected ? "bg-selected-wash" : "hover:bg-hover-wash active:bg-pressed-wash",
      )}
    >
      <span className="truncate text-body text-fg">
        <ServerText text={config.name} />
      </span>
      {withheld ? null : (
        <span className="truncate text-small text-fg-muted">
          <ServerText text={endpointOf(config)} />
        </span>
      )}
    </button>
  );
}

function Group({
  title,
  configs,
  selectedId,
  withheld,
  onSelect,
}: {
  readonly title: string;
  readonly configs: readonly SshConfigVM[];
  readonly selectedId: string | undefined;
  readonly withheld: boolean;
  readonly onSelect: (id: string) => void;
}) {
  if (configs.length === 0) return null;
  return (
    <section aria-label={title} data-part={`ssh-group-${title.toLowerCase()}`} className="flex flex-col">
      <h4 className="m-0 flex items-center gap-sm px-lg pt-md pb-xs text-caption font-medium text-fg-subtle">
        {title}
        <Badge>{configs.length}</Badge>
      </h4>
      {configs.map((config) => (
        <Row key={config.id} config={config} selected={config.id === selectedId} withheld={withheld} onSelect={() => onSelect(config.id)} />
      ))}
    </section>
  );
}

export function SshList({ configs, detailsWithheld, selectedId, creating, onSelect, onNew, className }: SshListProps) {
  const global = configs.filter((c) => c.scope === "global").sort(byName);
  const workspace = configs.filter((c) => c.scope === "workspace").sort(byName);
  return (
    <div data-part="ssh-list" className={cn("min-h-0 flex-col", className)}>
      <div className="flex items-center justify-between gap-sm px-lg pt-md pb-xs">
        <span className="text-label text-fg">Configurations</span>
        <Button
          size="xs"
          variant="bordered"
          aria-pressed={creating}
          icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={onNew}
        >
          New
        </Button>
      </div>
      <ScrollArea className="min-h-0 flex-1" viewportClassName="px-sm pb-md">
        <Group title="Global" configs={global} selectedId={creating ? undefined : selectedId} withheld={detailsWithheld} onSelect={onSelect} />
        <Group title="Workspace" configs={workspace} selectedId={creating ? undefined : selectedId} withheld={detailsWithheld} onSelect={onSelect} />
      </ScrollArea>
    </div>
  );
}
