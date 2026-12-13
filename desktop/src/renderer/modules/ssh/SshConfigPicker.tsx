// The picker the Database connection form (and later Terminal and the API client) embeds to choose an SSH
// configuration (FUG-287, ssh.mdx §9): a dropdown of the configurations the user can see, a "…" button that opens
// the SSH configurations screen, and a copy button for the chosen endpoint. It only reads names and endpoints; a
// secret is never part of what it holds.

import { Check, Copy, Ellipsis } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { IconButton, Select, Tooltip } from "../../../kit";
import { endpointOf, sshFailureText, useSshConfigs, visibleText } from "../../data";
import { useOptionalSlotActions } from "../../slot";

export interface SshConfigPickerProps {
  /** The chosen configuration's id, or "" for none. */
  readonly value: string;
  readonly onChange: (id: string) => void;
  /** The workspace whose configurations are offered next to the global ones. */
  readonly workspaceId: string;
  readonly label?: string;
  readonly disabled?: boolean;
  /** Offer only global configurations (a global connection cannot depend on a workspace's). A chosen one that is not global still shows, so it is not dropped silently. */
  readonly onlyGlobal?: boolean;
  /** Opens the management screen; by default the picker opens it in a slot beside the one it sits in. */
  readonly onManage?: () => void;
}

const NONE = "none";
const COPIED_MS = 1500;

export function SshConfigPicker({
  value,
  onChange,
  workspaceId,
  label = "SSH configuration",
  disabled = false,
  onlyGlobal = false,
  onManage,
}: SshConfigPickerProps) {
  const list = useSshConfigs(workspaceId);
  const slot = useOptionalSlotActions();
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const all = list.data?.configs ?? [];
  const configs = onlyGlobal ? all.filter((c) => c.scope === "global") : all;
  const withheld = list.data?.detailsWithheld ?? false;
  const chosen = all.find((c) => c.id === value);
  // A saved choice that the list no longer holds (deleted, or in another workspace) stays visible so it is not dropped silently.
  const stale = value !== "" && list.data !== undefined && (!chosen || (onlyGlobal && chosen.scope !== "global"));

  const manage = () => {
    if (onManage) return onManage();
    const pane = { kind: "ssh" as const, title: "SSH configurations", ...(workspaceId ? { workspaceId } : {}) };
    if (slot?.openBeside) slot.openBeside(pane);
    else slot?.openInNewSlot(pane);
  };

  const copy = async () => {
    if (!chosen || withheld) return;
    try {
      await navigator.clipboard.writeText(endpointOf(chosen));
    } catch {
      return;
    }
    setCopied(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setCopied(false), COPIED_MS);
  };

  return (
    <div data-part="ssh-picker" className="flex flex-col gap-xs">
      <div className="flex items-end gap-sm">
        <div className="min-w-0 flex-1">
          <Select
            label={label}
            block
            alignItemWithTrigger={false}
            value={value === "" ? NONE : value}
            onValueChange={(next) => onChange(next === NONE || next === null ? "" : next)}
            options={[
              { value: NONE, label: "None" },
              ...configs.map((c) => ({ value: c.id, label: visibleText(c.name), detail: withheld ? undefined : visibleText(endpointOf(c)) })),
              ...(stale ? [{ value, label: "Unavailable configuration" }] : []),
            ]}
            placeholder={list.isLoading ? "Loading…" : "None"}
            disabled={disabled || list.isLoading}
          />
        </div>
        <Tooltip content="Manage SSH configurations" side="bottom">
          <IconButton
            variant="bordered"
            label="Manage SSH configurations"
            icon={<Ellipsis className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={manage}
          />
        </Tooltip>
        <Tooltip content={copied ? "Copied" : "Copy user@host:port"} side="bottom">
          <IconButton
            variant="bordered"
            label="Copy user@host:port"
            disabled={!chosen || withheld}
            icon={
              copied ? (
                <Check className="size-[var(--icon-sm)]" strokeWidth={2} aria-hidden />
              ) : (
                <Copy className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              )
            }
            onClick={() => void copy()}
          />
        </Tooltip>
      </div>
      {list.error ? (
        <p role="alert" className="m-0 text-small text-status-danger">
          {sshFailureText(list.error)}
        </p>
      ) : null}
    </div>
  );
}
