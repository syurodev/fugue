// The environment bar (FUG-351, api-client.mdx §4.3 and §10): a dropdown of the workspace's environments with their color and label,
// a red row while a `prod` environment is the active one, and the entry to the editor. Choosing one saves it in app state (not in
// a file) and the next send uses it.

import { Settings2 } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Button, cn, IconButton, Select, type SelectOption, Tooltip } from "../../../kit";
import { type ApiEnvironmentVM, apiFailureText, useActiveEnvironment, useApiCall, useApiEnvironments } from "../../data";
import { isProdLabel, swatchOf } from "./model/environment";
import type { ApiScope } from "./useApiScope";
import { apiViewStore } from "./viewStore";

const NONE = "__none__";
const NO_ENVIRONMENTS: readonly ApiEnvironmentVM[] = [];

function Dot({ color }: { readonly color: string }) {
  // The dot is painted from the palette class the stored color names; a color that is not one of the choices is an empty ring that keeps the alignment.
  return <span aria-hidden data-part="api-env-dot" className={cn("size-2 shrink-0 rounded-full", swatchOf(color) ?? "border border-border-subtle")} />;
}

function optionOf(env: ApiEnvironmentVM): SelectOption {
  return { value: env.name, label: env.name, icon: <Dot color={env.color} />, detail: env.label };
}

export function EnvironmentBar({
  scope,
  onFailure,
  onSuccess,
}: {
  readonly scope: ApiScope;
  readonly onFailure: (text: string) => void;
  readonly onSuccess: () => void;
}) {
  const environments = useApiEnvironments(scope.workspaceId, scope.rootName);
  const active = useActiveEnvironment(scope.workspaceId);
  const [pending, setPending] = useState<string | null>(null);
  const choose = useApiCall((actions, name: string) => actions.setActiveEnvironment(scope.workspaceId, name));
  const list = environments.data?.environments ?? NO_ENVIRONMENTS;
  const options = useMemo<readonly SelectOption[]>(() => [{ value: NONE, label: "No environment" }, ...list.map(optionOf)], [list]);
  const activeName = pending ?? active.data ?? "";
  const current = list.find((e) => e.name === activeName);
  const prod = current !== undefined && isProdLabel(current.label);
  // A read that failed is said, with a way to read it again: "No environment" would be a wrong answer.
  const readFailure = environments.error ?? active.error;
  const retry = () => {
    if (environments.error) environments.refetch();
    if (active.error) active.refetch();
  };

  return (
    <div data-part="api-env-bar" className="flex flex-col gap-xs">
      <div className="flex items-end gap-xs">
        <Select
          aria-label="Environment"
          block
          alignItemWithTrigger={false}
          options={options}
          value={current ? current.name : NONE}
          disabled={scope.workspaceId === "" || scope.rootName === ""}
          onValueChange={(next) => {
            if (next === null) return;
            const name = next === NONE ? "" : next;
            setPending(name);
            choose
              .run(name)
              .then(onSuccess)
              .catch((error: unknown) => onFailure(apiFailureText(error as Parameters<typeof apiFailureText>[0])))
              .finally(() => setPending(null));
          }}
          className="min-w-0 flex-1"
        />
        <Tooltip content="Edit environments" side="bottom">
          <IconButton
            size="sm"
            variant="ghost"
            label="Edit environments"
            onClick={() => apiViewStore.getState().select({ kind: "environments" })}
            icon={<Settings2 className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          />
        </Tooltip>
      </div>
      {readFailure ? (
        <div data-part="api-env-error" role="alert" className="flex items-center justify-between gap-sm text-caption text-status-danger">
          <span className="min-w-0">{apiFailureText(readFailure)}</span>
          <Button size="xs" variant="bordered" onClick={retry}>
            Retry
          </Button>
        </div>
      ) : null}
      {current ? (
        <div
          data-part="api-env-label-row"
          data-prod={prod ? "true" : undefined}
          className={cn(
            "flex min-h-6 items-center gap-sm rounded-md px-sm text-caption",
            prod ? "bg-tone-danger-bg text-tone-danger-fg" : "bg-fill-soft text-fg-muted",
          )}
        >
          <Dot color={current.color} />
          <Badge code variant={prod ? "status" : "neutral"} status="danger" className={cn(prod && "bg-transparent")}>
            {current.label}
          </Badge>
          <span className="min-w-0 truncate">
            {prod ? (current.warnBeforeProdWrites ? "Production: writes ask first" : "Production") : "Active environment"}
          </span>
        </div>
      ) : null}
    </div>
  );
}
