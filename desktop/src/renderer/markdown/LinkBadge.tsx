import { BookMarked, CircleDot, GitCommit, GitPullRequest, Link as LinkIcon, type LucideIcon, Ticket } from "lucide-react";
import { cn } from "../../kit";
import type { LinkBadgeKind, LinkBadge as LinkBadgeModel } from "./linkBadgeModel";

const ICONS: Record<LinkBadgeKind, LucideIcon> = {
  "pull-request": GitPullRequest,
  issue: CircleDot,
  commit: GitCommit,
  repository: BookMarked,
  linear: Ticket,
  jira: Ticket,
  link: LinkIcon,
};

/**
 * A bare link drawn as a badge, in the family of FileBadge. It is the link itself, so the URL policy and the system
 * browser handoff are the caller's: it passes the href it already vetted. The label is not selectable and the full
 * address is a visually hidden, selectable span, so copying the text gives the address, not the label.
 */
export function LinkBadge({ href, badge }: { readonly href: string; readonly badge: LinkBadgeModel }) {
  const Icon = ICONS[badge.kind];
  return (
    <a
      href={href}
      target="_blank"
      rel="noopener noreferrer"
      title={href}
      data-part="link-badge"
      data-kind={badge.kind}
      className={cn(
        "inline-flex min-h-[var(--control-xs)] max-w-full items-center gap-xs rounded-full border border-border-subtle bg-surface-base px-md align-middle text-fg no-underline",
        "hover:bg-fill-soft focus-visible:outline-2 focus-visible:outline-focus-border",
      )}
    >
      <Icon className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
      <span className="truncate font-mono text-code-small select-none">{badge.label}</span>
      <span className="sr-only" aria-hidden>
        {href}
      </span>
    </a>
  );
}
