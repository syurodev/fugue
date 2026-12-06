import { Badge, Banner, Spinner } from "../../../kit";
import { useEffectiveConfig } from "../../data";
import { effectiveRows, tierLabel } from "./settingsModel";

/** The merged four-tier config with the tier each key came from. Read only. */
export function EffectiveConfigView({ workspaceId }: { readonly workspaceId: string }) {
  const config = useEffectiveConfig(workspaceId);
  if (config.isLoading) return <Spinner />;
  if (config.error || !config.data)
    return <Banner kind="danger" message="Could not read the effective configuration." actionLabel="Retry" onAction={() => void config.refetch()} />;
  const rows = effectiveRows(config.data);
  return (
    <ul className="m-0 flex list-none flex-col p-0" data-part="effective-config">
      {rows.map((row) => (
        <li key={row.key} className="flex flex-wrap items-baseline justify-between gap-sm border-b border-border-subtle py-sm">
          <span className="min-w-0 truncate font-mono text-small text-fg">{row.key}</span>
          <span className="flex min-w-0 items-center gap-md">
            <span className="min-w-0 truncate font-mono text-small text-fg-muted">{row.value}</span>
            <Badge variant="neutral">{tierLabel(row.tier)}</Badge>
          </span>
        </li>
      ))}
    </ul>
  );
}
