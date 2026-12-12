import { Check } from "lucide-react";
import { Badge, Button, PanelCard } from "../../../kit";
import { type AccountVM, isLoginActive, type LoginEntryVM } from "../../data";
import { AccountLoginBlock } from "./AccountLoginBlock";
import { AccountQuotaRows } from "./AccountQuotaRows";
import { accountLoginChip, checkedLabel, extraAccountsNote, shouldShowLoginSection, signInButtonLabel, vendorDisplayName } from "./accountsHelpers";

export interface AccountCardProps {
  readonly account: AccountVM;
  readonly login: LoginEntryVM | undefined;
  readonly nowMs: number;
  readonly checking: boolean;
  readonly checkingVendor: boolean;
  readonly hasListError: boolean;
  readonly onRetry: (vendor: string) => void;
  readonly onStartLogin: (vendor: string) => void;
  readonly onCancelLogin: (vendor: string) => void;
  readonly onSubmitCode: (vendor: string, loginId: string, code: string) => Promise<boolean>;
  readonly onDismissLogin: (vendor: string) => void;
  readonly onOpenUrl: (url: string) => void;
}

/**
 * One vendor account card (desktop-app §5.5, DA-E14, DA-E18, DA-E23):
 * - Header: vendor title (`type.title`), exactly one login status chip in strict
 *   precedence, muted `checked <age>`, and at most one contextual action button.
 * - Body: muted hint (not installed / check failed) or quota rows / empty quota text.
 * - Optional in-card login block while login is running or reporting failure.
 */
export function AccountCard({
  account,
  login,
  nowMs,
  checking,
  checkingVendor,
  hasListError,
  onRetry,
  onStartLogin,
  onCancelLogin,
  onSubmitCode,
  onDismissLogin,
  onOpenUrl,
}: AccountCardProps) {
  const chip = accountLoginChip(account, nowMs, checking, hasListError);
  const checked = checkedLabel(account, nowMs);
  const extraNote = extraAccountsNote(account);
  const loginActive = isLoginActive(login);
  const showLogin = shouldShowLoginSection(login);

  const headerAction = loginActive ? (
    <Button variant="danger" size="sm" busy={Boolean(login?.cancelling)} onClick={() => onCancelLogin(account.vendor)}>
      Cancel
    </Button>
  ) : chip.retry ? (
    <Button variant="secondary" size="sm" busy={checkingVendor} onClick={() => onRetry(account.vendor)}>
      Retry
    </Button>
  ) : chip.signIn ? (
    <Button variant="secondary" size="sm" onClick={() => onStartLogin(account.vendor)}>
      {signInButtonLabel(login)}
    </Button>
  ) : null;

  return (
    <PanelCard className="gap-md">
      <div data-part="account-card" data-vendor={account.vendor} className="flex flex-col gap-md">
        <div data-part="account-card-header" className="flex flex-wrap items-center justify-between gap-sm">
          <div className="flex min-w-0 flex-wrap items-center gap-sm">
            <h3 data-part="account-vendor-title" className="text-title text-fg">
              {vendorDisplayName(account.vendor)}
            </h3>
            <Badge
              variant={chip.variant}
              status={chip.status}
              busy={chip.busy}
              icon={chip.checkIcon ? <Check className="size-[var(--icon-xs)]" strokeWidth={2} aria-hidden /> : undefined}
            >
              {chip.text}
            </Badge>
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-md">
            {checked ? (
              <span data-part="account-checked-age" className="text-small text-fg-muted">
                {checked}
              </span>
            ) : null}
            {headerAction}
          </div>
        </div>

        {chip.hint ? (
          <p data-part="account-hint" className="text-small text-fg-muted">
            {chip.hint}
          </p>
        ) : (
          <AccountQuotaRows account={account} nowMs={nowMs} />
        )}

        {extraNote ? (
          <p data-part="account-extra-accounts-note" className="text-small text-fg-muted">
            {extraNote}
          </p>
        ) : null}

        {showLogin && login ? (
          <AccountLoginBlock vendor={account.vendor} login={login} onSubmitCode={onSubmitCode} onDismiss={onDismissLogin} onOpenUrl={onOpenUrl} />
        ) : null}
      </div>
    </PanelCard>
  );
}
