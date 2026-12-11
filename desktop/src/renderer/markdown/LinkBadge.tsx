import { BookMarked, CircleDot, ExternalLink, GitCommit, GitPullRequest, Link2, Link as LinkIcon, type LucideIcon, Ticket } from "lucide-react";
import { useState } from "react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger, cn, HoverCard, HoverCardContent, HoverCardTrigger } from "../../kit";
import { copyText } from "../data";
import type { LinkBadgeKind, LinkBadge as LinkBadgeModel } from "./linkBadgeModel";
import { isAllowedLink } from "./urlPolicy";
import { HOVER_DELAY_MS, useArmedHover } from "./useArmedHover";

const ICONS: Record<LinkBadgeKind, LucideIcon> = {
  "pull-request": GitPullRequest,
  issue: CircleDot,
  commit: GitCommit,
  repository: BookMarked,
  linear: Ticket,
  jira: Ticket,
  link: LinkIcon,
};

const KIND_LABELS: Record<LinkBadgeKind, string> = {
  "pull-request": "Pull request",
  issue: "Issue",
  commit: "Commit",
  repository: "Repository",
  linear: "Linear issue",
  jira: "Jira issue",
  link: "Link",
};

const BADGE_CLASS = cn(
  "inline-flex min-h-[var(--control-xs)] max-w-full items-center gap-xs rounded-full border border-border-subtle bg-surface-base px-md align-middle text-fg no-underline",
  "hover:bg-fill-soft focus-visible:outline-2 focus-visible:outline-focus-border",
);

/** The host name of an address, for the hover card; empty when it does not parse. */
export function domainOf(href: string): string {
  try {
    return new URL(href).host.replace(/^www\./, "");
  } catch {
    return "";
  }
}

/**
 * Opens an address in the system browser through the same hardened `window.open` an anchor click reaches: the main
 * process lets only https, http and mailto through. The check here keeps a menu action from sending anything else.
 */
function openInBrowser(href: string): void {
  if (isAllowedLink(href)) window.open(href, "_blank", "noopener,noreferrer");
}

function Contents({ href, badge }: { readonly href: string; readonly badge: LinkBadgeModel }) {
  const Icon = ICONS[badge.kind];
  return (
    <>
      <Icon className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
      <span className="truncate font-mono text-code-small select-none">{badge.label}</span>
      <span className="sr-only" aria-hidden>
        {href}
      </span>
    </>
  );
}

/**
 * A bare link drawn as a badge, in the family of FileBadge. It is the link itself, so the URL policy and the system
 * browser handoff are the caller's: it passes the href it already vetted. The label is not selectable and the full
 * address is a visually hidden, selectable span, so copying the text gives the address, not the label. The first
 * hover mounts the hover card (full address and domain) and the context menu (open in browser, copy link); a badge
 * that is never hovered stays one anchor.
 */
export function LinkBadge({ href, badge }: { readonly href: string; readonly badge: LinkBadgeModel }) {
  const [armed, setArmed] = useState(false);
  if (!armed) {
    return (
      <a
        href={href}
        target="_blank"
        rel="noopener noreferrer"
        title={href}
        data-part="link-badge"
        data-kind={badge.kind}
        onPointerEnter={() => setArmed(true)}
        className={BADGE_CLASS}
      >
        <Contents href={href} badge={badge} />
      </a>
    );
  }
  return <ArmedLinkBadge href={href} badge={badge} />;
}

function ArmedLinkBadge({ href, badge }: { readonly href: string; readonly badge: LinkBadgeModel }) {
  const { open, setOpen, trigger } = useArmedHover<HTMLAnchorElement>();
  return (
    <ContextMenu>
      <ContextMenuTrigger render={<span className="inline-flex max-w-full align-middle" />}>
        <HoverCard open={open} onOpenChange={setOpen}>
          <HoverCardTrigger
            ref={trigger}
            delay={HOVER_DELAY_MS}
            closeDelay={120}
            href={href}
            target="_blank"
            rel="noopener noreferrer"
            title={href}
            data-part="link-badge"
            data-kind={badge.kind}
            className={BADGE_CLASS}
          >
            <Contents href={href} badge={badge} />
          </HoverCardTrigger>
          <HoverCardContent side="bottom" align="start" className="w-[22rem] max-w-[90vw]">
            <div data-part="link-card" className="flex min-w-0 flex-col gap-xs">
              <div className="flex min-w-0 items-center gap-xs text-caption text-fg-muted">
                <span>{KIND_LABELS[badge.kind]}</span>
                <span aria-hidden>·</span>
                <span className="truncate font-medium text-fg">{domainOf(href)}</span>
              </div>
              <span className="break-all font-mono text-code-small text-fg">{href}</span>
            </div>
          </HoverCardContent>
        </HoverCard>
      </ContextMenuTrigger>
      <ContextMenuContent data-part="link-context-menu" side="bottom" align="start">
        <ContextMenuItem onClick={() => openInBrowser(href)}>
          <ExternalLink className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
          Open in browser
        </ContextMenuItem>
        <ContextMenuItem onClick={() => void copyText(href)}>
          <Link2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
          Copy link
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
