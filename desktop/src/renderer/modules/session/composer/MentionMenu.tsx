import { cn, FileTypeIcon } from "../../../../kit";
import type { MentionItem } from "./mentionMenuModel";

export interface MentionMenuProps {
  readonly id: string;
  readonly dirPath: string;
  readonly items: readonly MentionItem[];
  readonly loading: boolean;
  readonly error: boolean;
  readonly activeKey: string | undefined;
  readonly optionId: (key: string) => string;
  readonly onHover: (key: string) => void;
  readonly onPick: (key: string) => void;
}

/**
 * Floating `@` file & folder mention picker above the prompt. Focus stays in the textarea, which points
 * at the highlighted row via `aria-activedescendant`. All paths are rendered as plain text.
 */
export function MentionMenu({ id, dirPath, items, loading, error, activeKey, optionId, onHover, onPick }: MentionMenuProps) {
  return (
    <div
      id={id}
      role="listbox"
      aria-label="Files and folders"
      data-part="mention-menu"
      className="absolute inset-x-0 bottom-full mb-xs max-h-[min(320px,50vh)] overflow-y-auto overscroll-contain rounded-xl border border-border-subtle bg-surface-raised p-xs shadow-float"
    >
      <div aria-hidden className="flex items-center justify-between px-md py-xs text-caption text-fg-subtle select-none">
        <span>Files &amp; folders</span>
        {dirPath ? <span className="truncate font-mono text-micro text-fg-muted">{dirPath}/</span> : null}
      </div>
      {loading && items.length === 0 ? (
        <div className="px-md py-sm text-small text-fg-muted select-none">Searching workspace…</div>
      ) : error ? (
        <div className="px-md py-sm text-small text-fg-muted select-none">Could not list files</div>
      ) : items.length === 0 ? (
        <div className="px-md py-sm text-small text-fg-muted select-none">No matching files</div>
      ) : (
        items.map((item) => {
          const active = item.key === activeKey;
          return (
            // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard navigation belongs to the textarea via aria-activedescendant
            <div
              key={item.key}
              id={optionId(item.key)}
              role="option"
              tabIndex={-1}
              aria-selected={active}
              onMouseDown={(event) => event.preventDefault()}
              onMouseMove={() => !active && onHover(item.key)}
              onClick={() => onPick(item.key)}
              className={cn(
                "flex min-h-[var(--row-height)] w-full cursor-pointer items-center justify-between gap-md rounded-md px-md text-body text-fg select-none",
                active && "bg-hover-wash",
              )}
            >
              <span className="flex min-w-0 items-center gap-sm">
                <FileTypeIcon name={item.path} folder={item.isDir} size="sm" />
                <span className="truncate font-mono text-code-small">
                  {item.path}
                  {item.isDir ? "/" : ""}
                </span>
              </span>
              <span className="shrink-0 text-micro text-fg-muted">{active ? "Enter" : item.isDir ? "Folder" : "File"}</span>
            </div>
          );
        })
      )}
    </div>
  );
}
