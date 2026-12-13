import { X } from "lucide-react";
import { type ReactNode, useEffect, useRef } from "react";
import { cn } from "./cn";
import { IconButton } from "./IconButton";
import { ShadcnTabs, ShadcnTabsList, ShadcnTabsTrigger } from "./shadcn-tabs";
import { Tooltip } from "./Tooltip";

export interface DocumentTab {
  readonly id: string;
  /** Visible name of the tab; also the subject of the close button's accessible name. */
  readonly label: string;
  /** Leading icon (lucide at the kit icon size, `aria-hidden`); the label stays the accessible name. */
  readonly icon: ReactNode;
  /** Trailing marker inside the tab (a modified dot, a "key" tag). */
  readonly badge?: ReactNode;
  readonly title?: string;
  /** Sets `data-modified` on the tab so callers and tests can read it. */
  readonly modified?: boolean;
}

export interface DocumentTabsProps {
  readonly tabs: readonly DocumentTab[];
  readonly value: string;
  readonly onValueChange: (id: string) => void;
  readonly onClose: (id: string) => void;
  readonly "aria-label": string;
  /** `data-part` of the strip itself. */
  readonly stripPart?: string;
  /** `data-part` of each tab (its wrapper, which holds the trigger and the close button). */
  readonly tabPart?: string;
  readonly className?: string;
}

/**
 * The strip of open documents (files, tables): shadcn default tabs, a close button per tab, a sideways scroll without a bar when there are
 * many, and the active tab kept in view. Arrow keys, Home and End move between tabs (Base UI); the wheel scrolls the strip sideways.
 */
export function DocumentTabs({ tabs, value, onValueChange, onClose, stripPart, tabPart = "document-tab", className, ...rest }: DocumentTabsProps) {
  const strip = useRef<HTMLDivElement>(null);
  const hasTabs = tabs.length > 0;
  useEffect(() => {
    void hasTabs;
    const el = strip.current;
    if (!el) return;
    const onWheel = (event: WheelEvent) => {
      // A trackpad already sends deltaX; a wheel sends deltaY only, which a strip with nothing to scroll vertically turns sideways.
      if (event.deltaX !== 0 || event.deltaY === 0 || el.scrollWidth <= el.clientWidth) return;
      el.scrollLeft += event.deltaMode === WheelEvent.DOM_DELTA_LINE ? event.deltaY * 16 : event.deltaY;
      event.preventDefault();
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [hasTabs]);
  const count = tabs.length;
  useEffect(() => {
    void value;
    void count;
    const el = strip.current;
    const tab = el?.querySelector<HTMLElement>("[data-selected]");
    if (!el || !tab) return;
    const box = el.getBoundingClientRect();
    const at = tab.getBoundingClientRect();
    if (at.left < box.left) el.scrollLeft -= box.left - at.left;
    else if (at.right > box.right) el.scrollLeft += at.right - box.right;
  }, [value, count]);

  return (
    <ShadcnTabs value={value} onValueChange={(v) => typeof v === "string" && onValueChange(v)} className={cn("min-w-0 gap-0", className)}>
      <ShadcnTabsList
        ref={strip}
        aria-label={rest["aria-label"]}
        data-part={stripPart}
        className="max-w-full justify-start gap-0.5 overflow-x-auto overflow-y-hidden overscroll-x-contain [scrollbar-width:none]"
      >
        {tabs.map((t) => (
          <div
            key={t.id}
            data-part={tabPart}
            data-modified={t.modified || undefined}
            data-selected={t.id === value || undefined}
            className="relative flex max-w-56 shrink-0 items-center self-stretch"
          >
            <ShadcnTabsTrigger value={t.id} title={t.title} className="h-auto min-w-0 flex-initial after:hidden self-stretch gap-xs ps-md pe-7 text-small">
              {t.icon}
              <span className="min-w-0 flex-1 truncate">{t.label}</span>
              {t.badge}
            </ShadcnTabsTrigger>
            <Tooltip content={`Close ${t.label}`} side="bottom">
              <IconButton
                size="xs"
                label={`Close ${t.label}`}
                title=""
                onClick={() => onClose(t.id)}
                className="absolute end-0.5 z-sticky size-5 min-h-0 min-w-0"
                icon={<X className="size-3 text-icon-muted" strokeWidth={1.75} aria-hidden />}
              />
            </Tooltip>
          </div>
        ))}
      </ShadcnTabsList>
    </ShadcnTabs>
  );
}
