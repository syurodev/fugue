import { HelpCircle } from "lucide-react";
import { cn, Progress, Tooltip } from "../../../kit";
import type { AccountVM, QuotaWindowVM } from "../../data";
import {
  emptyQuotaMessage,
  formatWindowRightText,
  formatWindowTooltip,
  groupWindows,
  quotaRowLabel,
  vendorDisplayName,
  windowProgressTone,
} from "./accountsHelpers";

export interface AccountQuotaRowsProps {
  readonly account: AccountVM;
  readonly nowMs: number;
}

/**
 * Quota rows for one account card (DA-E14, DA-E23):
 * - When `windows` is empty or `quotaKnown` is false: a muted text note (never grey bars), or nothing for a signed-out agy account.
 * - Otherwise: one row per window (under a title per group when the vendor groups its windows) with short label, two-tier segmented Progress bar
 *   (`Secondary` = host-supplied `quotaGate`), right-aligned percentage or "Limit", and
 *   reset time + team gate notice strictly in the row tooltip.
 */
export function AccountQuotaRows({ account, nowMs }: AccountQuotaRowsProps) {
  if (!account.quotaKnown || account.windows.length === 0) {
    const note = emptyQuotaMessage(account);
    if (note === "") return null;
    return (
      <div data-part="account-quota-note" className="flex items-center gap-sm text-small text-fg-muted">
        <HelpCircle className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
        <span className="min-w-0 flex-1">{note}</span>
      </div>
    );
  }

  const groups = groupWindows(account.windows);
  // A vendor that groups its windows (agy) gets a title per group; any other
  // account keeps the single flat list.
  const [only] = groups;
  if (groups.length === 1 && only && only.title === "") {
    return (
      <div data-part="account-quota-rows" className="flex flex-col gap-sm">
        {only.windows.map((win) => (
          <QuotaWindowRow key={win.name} account={account} win={win} nowMs={nowMs} />
        ))}
      </div>
    );
  }
  return (
    <div data-part="account-quota-rows" className="flex flex-col gap-md">
      {groups.map((group) => (
        <div key={group.title} data-part="quota-group" data-group={group.title} className="flex flex-col gap-xs">
          <span data-part="quota-group-title" className="text-label text-fg">
            {group.title}
          </span>
          {group.windows.map((win) => (
            <QuotaWindowRow key={win.name} account={account} win={win} nowMs={nowMs} />
          ))}
        </div>
      ))}
    </div>
  );
}

interface QuotaWindowRowProps {
  readonly account: AccountVM;
  readonly win: QuotaWindowVM;
  readonly nowMs: number;
}

function QuotaWindowRow({ account, win, nowMs }: QuotaWindowRowProps) {
  const label = quotaRowLabel(win);
  const right = formatWindowRightText(win.utilization, win.status);
  const tooltip = formatWindowTooltip(win.resetsAt, account.quotaGate, nowMs);
  const tone = windowProgressTone(win.status);
  const subject = win.group ? `${vendorDisplayName(account.vendor)} ${win.group} ${label}` : `${vendorDisplayName(account.vendor)} ${label}`;

  return (
    <Tooltip content={tooltip}>
      <div data-part="quota-window-row" data-window={win.name} className="flex items-center gap-md rounded-xs py-xxs">
        <span data-part="quota-window-label" className="min-w-[28px] max-w-[8rem] shrink-0 truncate text-small text-fg-muted">
          {label}
        </span>
        <div className="min-w-0 flex-1">
          <Progress value={win.utilization} secondary={account.quotaGate} tone={tone} size="md" label={`${subject} quota`} />
        </div>
        <span
          data-part="quota-window-value"
          className={cn("kit-tabular min-w-[44px] shrink-0 text-right text-label", right.rejected ? "text-status-danger" : "text-fg")}
        >
          {right.text}
        </span>
      </div>
    </Tooltip>
  );
}
