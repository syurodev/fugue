import { HelpCircle, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Banner, Button, cn, IconButton, SlotContainer, Tooltip } from "../../../kit";
import { ACCOUNT_STALE_AFTER_MS, useAccounts } from "../../data";
import { type SlotProps, useSlotChrome } from "../../slot";
import { AccountCard } from "./AccountCard";
import { openSafeHttpsUrl } from "./loginUrls";

const RELATIVE_TIME_TICK_MS = 30_000;

export function AccountsSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  const {
    accounts,
    hasSnapshot,
    logins,
    refreshing,
    checking,
    listError,
    newestCheckAtMs,
    isLoading,
    refreshAll,
    retryVendor,
    startLogin,
    cancelLogin,
    submitLoginCode,
    dismissLogin,
  } = useAccounts();

  const [nowMs, setNowMs] = useState(() => Date.now());
  const [openUrlError, setOpenUrlError] = useState<string | null>(null);
  const checkedOnOpenRef = useRef(false);

  // Keep relative ages ("just now", "2m ago", "Paused · 1h35m") fresh while open.
  useEffect(() => {
    const timer = setInterval(() => setNowMs(Date.now()), RELATIVE_TIME_TICK_MS);
    return () => clearInterval(timer);
  }, []);

  // Auto-check all vendors once on pane open if the newest check is older than 60s (DA-E23).
  useEffect(() => {
    if (checkedOnOpenRef.current || isLoading) return;
    if (!hasSnapshot && listError === null) return;
    checkedOnOpenRef.current = true;
    const now = Date.now();
    const stale = newestCheckAtMs === null || now - newestCheckAtMs > ACCOUNT_STALE_AFTER_MS;
    if (stale) {
      refreshAll();
    }
  }, [hasSnapshot, isLoading, listError, newestCheckAtMs, refreshAll]);

  const handleOpenUrl = (url: string) => {
    const res = openSafeHttpsUrl(url);
    if (!res.ok) {
      setOpenUrlError(res.error);
      return;
    }
    setOpenUrlError(null);
  };

  const bannerError = listError ?? openUrlError;
  const bannerNode = bannerError ? (
    <Banner
      kind="danger"
      title="Accounts error"
      message={bannerError}
      dismissible={Boolean(openUrlError && !listError)}
      onDismiss={() => setOpenUrlError(null)}
    />
  ) : undefined;

  const headerExtras = (
    <Tooltip content="Refresh accounts" side="bottom">
      <IconButton
        size="xs"
        variant="ghost"
        label="Refresh accounts"
        disabled={refreshing}
        onClick={refreshAll}
        icon={<RefreshCw className={cn("size-[var(--icon-sm)]", refreshing && "animate-spin")} strokeWidth={1.5} aria-hidden />}
      />
    </Tooltip>
  );

  const isEmpty = !hasSnapshot && accounts.length === 0;

  return (
    <SlotContainer
      chrome={chrome}
      layout="full"
      headerExtras={headerExtras}
      banner={bannerNode}
      loading={isLoading}
      empty={isEmpty}
      emptyProps={{
        icon: <HelpCircle className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
        title: "Account status unknown",
        description: "Refresh to read vendor login status and rate-limit windows from the host.",
        action: (
          <Button variant="primary" size="sm" busy={refreshing} onClick={refreshAll}>
            Refresh
          </Button>
        ),
      }}
    >
      <div data-part="accounts-list" data-testid="accounts-list" className="flex flex-col gap-md">
        {accounts.map((account) => (
          <AccountCard
            key={account.vendor}
            account={account}
            login={logins[account.vendor]}
            nowMs={nowMs}
            checking={refreshing || Boolean(checking[account.vendor])}
            checkingVendor={Boolean(checking[account.vendor])}
            hasListError={Boolean(listError)}
            onRetry={retryVendor}
            onStartLogin={startLogin}
            onCancelLogin={cancelLogin}
            onSubmitCode={submitLoginCode}
            onDismissLogin={dismissLogin}
            onOpenUrl={handleOpenUrl}
          />
        ))}
      </div>
    </SlotContainer>
  );
}
