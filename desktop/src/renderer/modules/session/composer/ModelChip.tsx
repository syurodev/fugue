import { Check, ChevronDown, ChevronRight, Sparkles } from "lucide-react";
import { useState } from "react";
import { Chip, cn, Popover, Spinner, TextField } from "../../../../kit";
import { EFFORT_LEVELS, VENDOR_LABELS, type VendorId } from "../../../data";
import { ChipButton } from "./ChipButton";
import { buildModelMenu, type DraftChoice, type MenuGroup, type MenuRow, modelChipLabel, type VendorMenuInput } from "./draftModel";

export const READ_ONLY_CHIP_TOOLTIP = "Fixed for this session — start a new session to change it";

function Row({ row, onPick }: { readonly row: MenuRow; readonly onPick: () => void }) {
  return (
    <button
      type="button"
      aria-pressed={row.checked}
      onClick={onPick}
      className="kit-focus-ring flex min-h-[var(--row-height)] w-full cursor-pointer items-center gap-md rounded-sm px-md text-left text-body text-fg hover:bg-hover-wash"
    >
      <span className="inline-flex size-[var(--icon-sm)] shrink-0 items-center justify-center">
        {row.checked ? <Check className="size-[var(--icon-sm)]" strokeWidth={1.75} aria-hidden /> : null}
      </span>
      <span className="truncate">{row.label}</span>
      {row.sub ? <span className="truncate text-small text-fg-subtle">{row.sub}</span> : null}
    </button>
  );
}

function Group({
  group,
  showHeader,
  onPick,
}: {
  readonly group: MenuGroup;
  readonly showHeader: boolean;
  readonly onPick: (vendor: VendorId, model: string) => void;
}) {
  const [more, setMore] = useState(false);
  const dim = group.reason !== null && group.rows.length === 0;
  return (
    <fieldset
      aria-label={group.title}
      data-vendor={group.vendor}
      className={cn("m-0 flex min-w-0 flex-col border-0 p-0", dim && "opacity-[var(--opacity-disabled)]")}
    >
      <legend className="sr-only">{group.title}</legend>
      {showHeader || group.reason || group.loading ? (
        <div className="flex items-center gap-sm px-md py-xs text-caption text-fg-subtle">
          <Sparkles className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
          <span>{group.title}</span>
          {group.reason ? <span className="ml-auto">{group.reason}</span> : null}
          {group.loading ? <Spinner size="xs" label={`Loading ${group.title} models`} /> : null}
        </div>
      ) : null}
      {group.rows.map((row) => (
        <Row key={`${row.kind}:${row.id}`} row={row} onPick={() => onPick(group.vendor, row.id)} />
      ))}
      {group.more.length > 0 ? (
        <>
          <button
            type="button"
            aria-expanded={more}
            onClick={() => setMore((v) => !v)}
            className="kit-focus-ring flex min-h-[var(--row-height)] cursor-pointer items-center justify-between rounded-sm px-md text-left text-body text-fg-muted hover:bg-hover-wash"
          >
            <span>More models</span>
            <ChevronRight className={cn("size-[var(--icon-xs)] transition-transform", more && "rotate-90")} strokeWidth={1.75} aria-hidden />
          </button>
          {more ? group.more.map((row) => <Row key={row.id} row={row} onPick={() => onPick(group.vendor, row.id)} />) : null}
        </>
      ) : null}
    </fieldset>
  );
}

export interface ModelChipProps {
  readonly choice: DraftChoice;
  readonly hasEffort: boolean;
  /** The effort ids the selected model offers (without Auto); omitted offers every level. */
  readonly effortIds?: readonly string[];
  readonly inputs: readonly VendorMenuInput[];
  readonly recent: readonly string[];
  readonly onOpenChange: (open: boolean) => void;
  readonly onPick: (vendor: VendorId, model: string) => void;
  readonly onEffort: (effort: string) => void;
  /** After the session started the chip only reads. */
  readonly readOnly?: boolean;
  /** Hide the live effort picker while still displaying the current effort in the chip label. */
  readonly effortReadOnly?: boolean;
}

/** The model and effort chip, with vendor tabs and a nested effort submenu. */
export function ModelChip({
  choice,
  hasEffort,
  effortIds,
  inputs,
  recent,
  onOpenChange,
  onPick,
  onEffort,
  readOnly = false,
  effortReadOnly = false,
}: ModelChipProps) {
  const [query, setQuery] = useState("");
  const [custom, setCustom] = useState(false);
  const [open, setOpen] = useState(false);
  const [effortOpen, setEffortOpen] = useState(false);
  const [activeVendor, setActiveVendor] = useState<VendorId>(choice.vendor);
  const label = modelChipLabel(choice.vendor, choice.model, choice.effort, hasEffort);
  const icon = <Sparkles className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />;
  const full = `${VENDOR_LABELS[choice.vendor]} · ${label.model}${label.effort ? ` · ${label.effort}` : ""}`;

  if (readOnly) return <Chip readOnly icon={icon} label={label.model} suffix={label.effort ? `· ${label.effort}` : undefined} title={READ_ONLY_CHIP_TOOLTIP} />;

  const groups = buildModelMenu(inputs, choice, query);
  const searching = query.trim() !== "";
  const showTabs = groups.length > 1 && !searching;
  const activeGroup = groups.find((g) => g.vendor === activeVendor) ?? groups[0];
  const visibleGroups = showTabs && activeGroup ? [activeGroup] : groups;
  const customVendor = showTabs && activeGroup ? activeGroup.vendor : choice.vendor;
  const availableEfforts = EFFORT_LEVELS.filter((e) => e.id === "" || effortIds === undefined || effortIds.includes(e.id));
  const currentEffortLabel = availableEfforts.find((e) => e.id === choice.effort)?.label ?? "Auto";

  const pick = (vendor: VendorId, model: string) => {
    onPick(vendor, model);
    setEffortOpen(false);
    setOpen(false);
    onOpenChange(false);
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (next) {
          setActiveVendor(choice.vendor);
        } else {
          setQuery("");
          setCustom(false);
          setEffortOpen(false);
        }
        onOpenChange(next);
      }}
      side="top"
      className="w-[320px] p-xs"
      trigger={
        <ChipButton
          icon={icon}
          label={label.model}
          suffix={label.effort ? `· ${label.effort}` : undefined}
          trailing={<ChevronDown className="size-[var(--icon-xs)]" aria-hidden />}
          title={full}
        />
      }
    >
      <div data-part="model-menu" className="flex max-h-[420px] flex-col gap-xs">
        <TextField variant="search" placeholder="Search models" value={query} onValueChange={setQuery} />
        {showTabs ? (
          <div
            role="tablist"
            aria-label="Vendors"
            data-part="model-vendor-tabs"
            className="grid grid-flow-col auto-cols-fr gap-xxs rounded-md bg-fill-soft p-xxs"
          >
            {groups.map((group) => {
              const selected = group.vendor === activeGroup?.vendor;
              const unavailable = group.reason !== null && group.rows.length === 0;
              return (
                <button
                  key={group.vendor}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  onClick={() => setActiveVendor(group.vendor)}
                  className={cn(
                    "kit-focus-ring inline-flex min-w-0 cursor-pointer items-center justify-center gap-1 rounded-sm px-sm py-1 text-small font-medium",
                    selected ? "bg-surface-base text-fg shadow-xs" : "text-fg-muted hover:text-fg",
                    unavailable && !selected && "opacity-60",
                  )}
                >
                  <span className="truncate">{group.title}</span>
                  {group.loading ? <Spinner size="xs" label={`Loading ${group.title} models`} /> : null}
                </button>
              );
            })}
          </div>
        ) : null}
        <div className="flex min-h-0 flex-col gap-xs overflow-y-auto">
          {!searching && recent.length > 0 && (!showTabs || activeGroup?.vendor === choice.vendor) ? (
            <fieldset aria-label="Recent" className="m-0 flex min-w-0 flex-col border-0 p-0">
              <legend className="px-md py-xs text-caption text-fg-subtle">Recent</legend>
              {recent.map((id) => (
                <Row key={id} row={{ kind: "model", id, label: id, sub: "", checked: choice.model === id }} onPick={() => pick(choice.vendor, id)} />
              ))}
            </fieldset>
          ) : null}
          {visibleGroups.map((group) => (
            <Group key={group.vendor} group={group} showHeader={!showTabs} onPick={pick} />
          ))}
          {custom ? (
            <TextField
              placeholder={`Model id for ${VENDOR_LABELS[customVendor]}`}
              onSubmit={(value) => {
                if (value.trim() !== "") pick(customVendor, value.trim());
              }}
            />
          ) : (
            <button
              type="button"
              onClick={() => setCustom(true)}
              className="kit-focus-ring flex min-h-[var(--row-height)] cursor-pointer items-center rounded-sm px-md text-left text-body text-fg-muted hover:bg-hover-wash"
            >
              Custom model…
            </button>
          )}
        </div>
        {hasEffort && !effortReadOnly ? (
          <div className="border-t border-border-subtle pt-xs">
            <Popover
              open={effortOpen}
              onOpenChange={setEffortOpen}
              side="right"
              align="end"
              sideOffset={8}
              className="w-[240px] p-xs"
              trigger={
                <button
                  type="button"
                  data-part="effort-submenu-trigger"
                  aria-expanded={effortOpen}
                  className="kit-focus-ring flex min-h-[var(--row-height)] w-full cursor-pointer items-center justify-between rounded-sm px-md text-left text-body text-fg hover:bg-hover-wash"
                >
                  <span>Effort</span>
                  <span className="inline-flex items-center gap-xs text-small text-fg-muted">
                    <span>{currentEffortLabel}</span>
                    <ChevronRight className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
                  </span>
                </button>
              }
            >
              <div data-part="effort-submenu" className="flex flex-col gap-xs">
                <p className="m-0 px-md py-xs text-small text-fg-muted">Higher effort means more thorough responses, but takes longer.</p>
                <fieldset aria-label="Effort" className="m-0 flex flex-col gap-0.5 border-0 p-0">
                  <legend className="sr-only">Effort</legend>
                  {availableEfforts.map((e) => {
                    const selected = choice.effort === e.id;
                    return (
                      <button
                        key={e.id || "auto"}
                        type="button"
                        aria-pressed={selected}
                        onClick={() => onEffort(e.id)}
                        className="kit-focus-ring flex min-h-[var(--row-height)] w-full cursor-pointer items-center justify-between rounded-sm px-md text-left text-body text-fg hover:bg-hover-wash"
                      >
                        <span>{e.label}</span>
                        {selected ? <Check className="size-[var(--icon-sm)] text-[var(--palette-blue)]" strokeWidth={1.75} aria-hidden /> : null}
                      </button>
                    );
                  })}
                </fieldset>
              </div>
            </Popover>
          </div>
        ) : null}
      </div>
    </Popover>
  );
}
