import { ExternalLink, GitPullRequest } from "lucide-react";
import { Button, Trace, TraceIcon, TraceLine, TraceTitle } from "../../../../../kit";
import { openSafeHttpsUrl, type TranscriptItemVM } from "../../../../data";
import { summarizeCodeChange } from "../codeChangeModel";

/**
 * A code change the agent published (a pull request opened or pushed to): one quiet line with the host's sentence
 * as plain text and, when the vendor's address is a public https URL, an Open button. The button hands the address
 * to the system browser through the hardened external-link path; the app never fetches or loads it.
 */
export function CodeChangeRow({ item }: { readonly item: TranscriptItemVM }) {
  const change = summarizeCodeChange(item);
  const href = change.href;
  return (
    <div data-part="code-change-row" className="flex min-h-[var(--row-height)] min-w-0 items-center">
      <Trace>
        <TraceLine>
          <TraceIcon>
            <GitPullRequest strokeWidth={1.5} />
          </TraceIcon>
          <TraceTitle className="truncate text-body">{change.text}</TraceTitle>
          {href === null ? null : (
            <Button
              variant="link"
              size="xs"
              trailingIcon={<ExternalLink className="size-[var(--icon-sm)]" aria-hidden />}
              onClick={() => openSafeHttpsUrl(href)}
            >
              Open
            </Button>
          )}
        </TraceLine>
      </Trace>
    </div>
  );
}
