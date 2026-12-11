import { ExternalLink, FolderOpen, Link2, type LucideIcon, SquareArrowOutUpRight } from "lucide-react";
import { type ReactNode, useState } from "react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
  cn,
  FileTypeIcon,
  HoverCard,
  HoverCardContent,
  HoverCardTrigger,
} from "../../kit";
import {
  FILE_ACTION_LABELS,
  type FileAction,
  type FileRefsValue,
  isReferenceMissing,
  parseFileRef,
  parseLineSpec,
  snippetRange,
  useFileMissing,
  useFileRefs,
  useLocalFile,
} from "../data";
import { FileRefCard } from "./FileRefCard";
import { HOVER_DELAY_MS, useArmedHover } from "./useArmedHover";
import { useFileActions } from "./useFileActions";

export { parseFileRef };

export interface FileBadgeProps {
  readonly path: string;
  /** A line range such as `270-285`. */
  readonly lines?: string;
  readonly folder?: boolean;
  /** A deleted file: struck through and faint. */
  readonly struck?: boolean;
  /** The diff of the tool call that edited the file; the File slot offers it beside the file. */
  readonly diff?: string;
}

const BADGE_CLASS =
  "inline-flex min-h-[var(--control-xs)] max-w-full items-center gap-xs rounded-full border border-border-subtle bg-surface-base px-md align-middle";

function BadgeBody({ path, lines, folder, struck }: FileBadgeProps): ReactNode {
  return (
    <>
      <FileTypeIcon name={path} folder={folder} size="xs" />
      <span className={cn("truncate font-mono text-code-small text-fg", struck && "line-through")}>{path}</span>
      {lines ? <span className="shrink-0 font-mono text-code-small text-fg-subtle">:{lines}</span> : null}
    </>
  );
}

/** The path as plain text with a hint, for a reference the host said does not exist: never a dead link. */
function MissingFile({ path, lines }: Pick<FileBadgeProps, "path" | "lines">) {
  return (
    <span data-part="file-badge" data-state="missing" title={`${path}: file not found`} className="inline-flex max-w-full items-baseline gap-xs align-middle">
      <span className="truncate font-mono text-code-small text-fg-muted">
        {path}
        {lines ? `:${lines}` : ""}
      </span>
      <span className="shrink-0 text-caption text-fg-subtle">· file not found</span>
    </span>
  );
}

const MENU_ICONS: Readonly<Record<FileAction, LucideIcon>> = {
  "open-in-slot": SquareArrowOutUpRight,
  "open-default": ExternalLink,
  reveal: FolderOpen,
  "copy-path": Link2,
  "copy-relative-path": Link2,
};

/** A reference the host has been asked about: hover card, context menu and click. Mounted on first hover, never while idle. */
function ArmedFileBadge(props: FileBadgeProps & { readonly refs: FileRefsValue }) {
  const { path, lines, folder = false, struck = false, diff, refs } = props;
  const { line, lineEnd } = parseLineSpec(lines);
  const read = useLocalFile(refs.workspaceId, refs.rootName, path, folder ? undefined : snippetRange(line, lineEnd), true);
  const missing = useFileMissing(refs.workspaceId, refs.rootName, path) || read.failure === "not_found";
  const api = useFileActions(read.data, { path, line, lineEnd, diff });
  const { open, setOpen, trigger: triggerRef } = useArmedHover<HTMLAnchorElement>();
  if (missing) return <MissingFile path={path} lines={lines} />;

  const click = () => {
    if (folder) api.run("open-default");
    else refs.open({ path, line, lineEnd, diff });
  };
  const trigger = (
    <HoverCardTrigger
      ref={triggerRef}
      delay={HOVER_DELAY_MS}
      closeDelay={120}
      render={<button type="button" />}
      onClick={click}
      data-part="file-badge"
      data-interactive="true"
      title={lines ? `${path}:${lines}` : path}
      className={cn(BADGE_CLASS, "kit-focus-ring cursor-pointer hover:bg-fill-soft", struck && "opacity-60")}
    >
      <BadgeBody path={path} lines={lines} folder={folder} struck={struck} />
    </HoverCardTrigger>
  );
  return (
    <ContextMenu>
      <ContextMenuTrigger render={<span className="inline-flex max-w-full align-middle" />}>
        <HoverCard open={open} onOpenChange={setOpen}>
          {trigger}
          <HoverCardContent side="bottom" align="start" className="w-[26rem] max-w-[90vw] p-0">
            <FileRefCard path={path} line={line} lineEnd={lineEnd} read={read} api={api} folder={folder} />
          </HoverCardContent>
        </HoverCard>
      </ContextMenuTrigger>
      <ContextMenuContent data-part="file-context-menu" side="bottom" align="start">
        {api.actions.map((action) => {
          const Icon = MENU_ICONS[action];
          return (
            <ContextMenuItem key={action} onClick={() => api.run(action)}>
              <Icon className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              {FILE_ACTION_LABELS[action]}
            </ContextMenuItem>
          );
        })}
        {api.actions.length === 0 ? <ContextMenuItem disabled>Reading the file…</ContextMenuItem> : null}
      </ContextMenuContent>
    </ContextMenu>
  );
}

/**
 * One look for a file or folder everywhere: in prose, in tool rows and in search results. Inside a session it is a
 * button that opens the file in the File slot; the first hover mounts the hover card and the context menu, so a row
 * that is never hovered costs one button and no host call.
 */
export function FileBadge(props: FileBadgeProps) {
  const refs = useFileRefs();
  const { path, lines, folder, struck } = props;
  const [armed, setArmed] = useState(false);
  // A deleted file has nothing to preview, so it stays a plain badge.
  if (!refs || path === "" || struck) {
    return (
      <span data-part="file-badge" title={lines ? `${path}:${lines}` : path} className={cn(BADGE_CLASS, struck && "opacity-60")}>
        <BadgeBody path={path} lines={lines} folder={folder} struck={struck} />
      </span>
    );
  }
  if (armed) return <ArmedFileBadge {...props} refs={refs} />;
  if (isReferenceMissing(refs.workspaceId, refs.rootName, path)) return <MissingFile path={path} lines={lines} />;
  // A folder is not shown in the File slot; the first click only arms it, and its actions are on the armed badge.
  const onClick = folder ? () => setArmed(true) : () => refs.open({ path, ...parseLineSpec(lines), diff: props.diff });
  return (
    <button
      type="button"
      data-part="file-badge"
      data-interactive="true"
      title={lines ? `${path}:${lines}` : path}
      className={cn(BADGE_CLASS, "kit-focus-ring cursor-pointer hover:bg-fill-soft", struck && "opacity-60")}
      onPointerEnter={() => setArmed(true)}
      onClick={onClick}
    >
      <BadgeBody path={path} lines={lines} folder={folder} struck={struck} />
    </button>
  );
}
