// What the host said when it refused or stopped a send, next to the Send button (FUG-352, api-client.mdx §15): the variable names it is
// about and a link to the place that fixes it. It is a live region, so a screen reader hears it without moving focus.

import { Lock } from "lucide-react";
import { Button } from "../../../../kit";
import type { SendNotice } from "./model/failureNotice";

const FIX_LABEL: Record<Exclude<SendNotice["fix"], "none">, string> = {
  environment: "Open the environment editor",
  vault: "Open the vault to unlock it",
  approve: "Review the approval",
};

export function SendNoticeView({ notice, onFix }: { readonly notice: SendNotice; readonly onFix: (fix: SendNotice["fix"]) => void }) {
  return (
    <div
      role="alert"
      data-part="api-send-notice"
      data-fix={notice.fix}
      className="flex flex-wrap items-center gap-sm rounded-md bg-tone-danger-bg px-md py-sm text-small text-tone-danger-fg"
    >
      <span className="min-w-0">{notice.message}</span>
      {notice.names.map((name) => (
        <code key={name} className="inline-flex items-center gap-xs rounded-sm bg-canvas-bg px-xs font-mono text-code-small text-fg">
          {notice.fix === "vault" || notice.fix === "approve" ? <Lock className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden /> : null}
          {`{{${name}}}`}
        </code>
      ))}
      {notice.fix === "none" ? null : (
        <Button size="xs" variant="bordered" className="ml-auto" onClick={() => onFix(notice.fix)}>
          {FIX_LABEL[notice.fix]}
        </Button>
      )}
    </div>
  );
}
