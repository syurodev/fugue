import { HelpCircle } from "lucide-react";
import { cn, Progress, Tooltip } from "../../../kit";
import type { AccountVM } from "../../data";
import { emptyQuotaMessage, formatWindowRightText, formatWindowTooltip, shortWindowLabel, vendorDisplayName, windowProgressTone } from "./accountsHelpers";

export interface AccountQuotaRowsProps {
  readonly account: AccountVM;
  readonly nowMs: number;
}

/**
 * Quota rows for one account card (DA-E14, DA-E23):
 * - When `windows` is empty or `quotaKnown` is false: a muted text note (never grey bars).
 * - Otherwise: one row per window with short label, two-tier segmented Progress bar
 *   (`Secondary` = host-supplied `quotaGate`), right-aligned percentage or "Limit", and
 *   reset time + team gate notice strictly in the row tooltip.
 */
export function AccountQuotaRows({ account, nowMs }: AccountQuotaRowsProps) {
  if (!account.quotaKnown || account.windows.length === 0) {
    return (
      <div data-part="account-quota-note" className="flex items-center gap-sm text-small text-fg-muted">
        <HelpCircle className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
        <span className="min-w-0 flex-1">{emptyQuotaMessage(account)}</span>
      </div>
    );
  }

  return (
    <div data-part="account-quota-rows" className="flex flex-col gap-sm">
      {account.windows.map((win) => {
        const label = shortWindowLabel(win.name);
        const right = formatWindowRightText(win.utilization, win.status);
        const tooltip = formatWindowTooltip(win.resetsAt, account.quotaGate, nowMs);
        const tone = windowProgressTone(win.status);

        const row = (
          <div data-part="quota-window-row" data-window={win.name} className="flex items-center gap-md rounded-xs py-xxs">
            <span data-part="quota-window-label" className="min-w-[28px] shrink-0 text-small text-fg-muted">
              {label}
            </span>
            <div className="min-w-0 flex-1">
              <Progress
                value={win.utilization}
                secondary={account.quotaGate}
                tone={tone}
                size="md"
                label={`${vendorDisplayName(account.vendor)} ${label} quota`}
              />
            </div>
            <span
              data-part="quota-window-value"
              className={cn("kit-tabular min-w-[44px] shrink-0 text-right text-label", right.rejected ? "text-status-danger" : "text-fg")}
            >
              {right.text}
            </span>
          </div>
        );

        return (
          <Tooltip key={win.name} content={tooltip}>
            {row}
          </Tooltip>
        );
      })}
    </div>
  );
}
