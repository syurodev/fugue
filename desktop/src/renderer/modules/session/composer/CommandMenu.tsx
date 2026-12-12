import { cn, Tooltip } from "../../../../kit";
import type { CommandMenuGroup } from "./commandMenuModel";

export interface CommandMenuProps {
  readonly id: string;
  /** A line above the groups that is not a row; empty for none. */
  readonly note: string;
  readonly groups: readonly CommandMenuGroup[];
  /** The key of the highlighted row. */
  readonly activeKey: string | undefined;
  readonly optionId: (key: string) => string;
  readonly onHover: (key: string) => void;
  readonly onPick: (key: string) => void;
}

/**
 * The slash command list, a listbox that floats above the prompt. Focus stays in the textarea, which points
 * at the highlighted row with `aria-activedescendant`, so the kit's focus-taking menus do not fit here. A
 * command's name and the vendor's text are shown as plain text; nothing here parses them.
 */
export function CommandMenu({ id, note, groups, activeKey, optionId, onHover, onPick }: CommandMenuProps) {
  return (
    <div
      id={id}
      role="listbox"
      aria-label="Commands"
      data-part="command-menu"
      className="absolute inset-x-0 bottom-full mb-xs max-h-[min(320px,50vh)] overflow-y-auto overscroll-contain rounded-lg border border-border-subtle bg-surface-raised p-xs shadow-float"
    >
      {note ? (
        <div data-part="command-menu-note" className="px-md py-xs text-small text-fg-muted select-none">
          {note}
        </div>
      ) : null}
      {groups.map((group) => (
        <div key={group.id} data-group={group.id}>
          <div aria-hidden className="px-md py-xs text-caption text-fg-subtle select-none">
            {group.label}
          </div>
          {group.items.map((item) => {
            const row = (
              // biome-ignore lint/a11y/useKeyWithClickEvents: the keys belong to the textarea, which points here with aria-activedescendant
              <div
                key={item.key}
                id={optionId(item.key)}
                role="option"
                tabIndex={-1}
                aria-selected={item.key === activeKey}
                aria-disabled={item.disabled || undefined}
                data-disabled={item.disabled || undefined}
                // The textarea keeps the focus: a press must not move it.
                onMouseDown={(event) => event.preventDefault()}
                onMouseMove={() => !item.disabled && item.key !== activeKey && onHover(item.key)}
                onClick={() => !item.disabled && onPick(item.key)}
                className={cn(
                  "flex h-[var(--row-height)] w-full items-center justify-between gap-md rounded-sm px-md text-body text-fg select-none",
                  item.disabled ? "cursor-not-allowed opacity-[var(--opacity-disabled)]" : "cursor-pointer",
                  item.key === activeKey && "bg-hover-wash",
                )}
              >
                {/* The name stays the row's first span; it keeps up to 60% so a long description cannot push it out. */}
                <span className="max-w-[60%] shrink-0 truncate font-mono text-code-small">/{item.name}</span>
                {/* One line, cut with an ellipsis: a row is never taller and the menu never wider because of it. */}
                {item.description ? <span className="min-w-0 flex-1 truncate text-right text-small text-fg-muted">{item.description}</span> : null}
                {item.reason ? <span className="shrink-0 text-small text-fg-muted">{item.reason}</span> : null}
              </div>
            );
            return item.description ? (
              <Tooltip key={item.key} content={item.description} side="top" align="end" className="max-w-[min(420px,80vw)] items-start break-words">
                {row}
              </Tooltip>
            ) : (
              row
            );
          })}
        </div>
      ))}
    </div>
  );
}
