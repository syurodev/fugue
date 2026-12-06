import { Check, ChevronDown, Sparkles } from "lucide-react";
import { useState } from "react";
import { Chip, cn, Popover, Spinner, TextField } from "../../../../kit";
import { VENDOR_LABELS, type VendorId } from "../../../data";
import { ChipButton } from "./ChipButton";
import { buildModelMenu, type DraftChoice, type MenuGroup, type MenuRow, modelChipLabel, type VendorMenuInput } from "./draftModel";

export const READ_ONLY_CHIP_TOOLTIP = "Fixed for this session — start a new session to change it";

const EFFORTS: readonly { readonly id: string; readonly label: string }[] = [
  { id: "", label: "Auto" },
  { id: "low", label: "low" },
  { id: "medium", label: "med" },
  { id: "high", label: "high" },
  { id: "xhigh", label: "xhigh" },
  { id: "max", label: "max" },
];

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

function Group({ group, onPick }: { readonly group: MenuGroup; readonly onPick: (vendor: VendorId, model: string) => void }) {
  const [more, setMore] = useState(false);
  const dim = group.reason !== null && group.rows.length === 0;
  return (
    <fieldset
      aria-label={group.title}
      data-vendor={group.vendor}
      className={cn("m-0 flex min-w-0 flex-col border-0 p-0", dim && "opacity-[var(--opacity-disabled)]")}
    >
      <legend className="sr-only">{group.title}</legend>
      <div className="flex items-center gap-sm px-md py-xs text-caption text-fg-subtle">
        <Sparkles className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
        <span>{group.title}</span>
        {group.reason ? <span className="ml-auto">{group.reason}</span> : null}
        {group.loading ? <Spinner size="xs" label={`Loading ${group.title} models`} /> : null}
      </div>
      {group.rows.map((row) => (
        <Row key={`${row.kind}:${row.id}`} row={row} onPick={() => onPick(group.vendor, row.id)} />
      ))}
      {group.more.length > 0 ? (
        <>
          <button
            type="button"
            aria-expanded={more}
            onClick={() => setMore((v) => !v)}
            className="kit-focus-ring flex min-h-[var(--row-height)] cursor-pointer items-center rounded-sm px-md text-left text-body text-fg-muted hover:bg-hover-wash"
          >
            More models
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

/** The model and effort chip, and the grouped model menu it opens (desktop-app §5.7, v0.21). */
export function ModelChip({ choice, hasEffort, inputs, recent, onOpenChange, onPick, onEffort, readOnly = false, effortReadOnly = false }: ModelChipProps) {
  const [query, setQuery] = useState("");
  const [custom, setCustom] = useState(false);
  const [open, setOpen] = useState(false);
  const label = modelChipLabel(choice.vendor, choice.model, choice.effort, hasEffort);
  const icon = <Sparkles className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />;
  const full = `${VENDOR_LABELS[choice.vendor]} · ${label.model}${label.effort ? ` · ${label.effort}` : ""}`;

  if (readOnly) return <Chip readOnly icon={icon} label={label.model} suffix={label.effort ? `· ${label.effort}` : undefined} title={READ_ONLY_CHIP_TOOLTIP} />;

  const groups = buildModelMenu(inputs, choice, query);
  const pick = (vendor: VendorId, model: string) => {
    onPick(vendor, model);
    setOpen(false);
    onOpenChange(false);
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) {
          setQuery("");
          setCustom(false);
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
        <div className="flex min-h-0 flex-col gap-xs overflow-y-auto">
          {query.trim() === "" && recent.length > 0 ? (
            <fieldset aria-label="Recent" className="m-0 flex min-w-0 flex-col border-0 p-0">
              <legend className="px-md py-xs text-caption text-fg-subtle">Recent</legend>
              {recent.map((id) => (
                <Row key={id} row={{ kind: "model", id, label: id, sub: "", checked: choice.model === id }} onPick={() => pick(choice.vendor, id)} />
              ))}
            </fieldset>
          ) : null}
          {groups.map((group) => (
            <Group key={group.vendor} group={group} onPick={pick} />
          ))}
          {custom ? (
            <TextField
              placeholder={`Model id for ${VENDOR_LABELS[choice.vendor]}`}
              onSubmit={(value) => {
                if (value.trim() !== "") pick(choice.vendor, value.trim());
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
          <fieldset aria-label="Effort" className="m-0 flex min-w-0 items-center gap-xs border-0 border-t border-border-subtle p-0 px-xs pt-xs">
            <legend className="sr-only">Effort</legend>
            <span className="mr-xs text-small text-fg-muted">Effort</span>
            {EFFORTS.map((e) => (
              <button
                key={e.id || "auto"}
                type="button"
                aria-pressed={choice.effort === e.id}
                onClick={() => onEffort(e.id)}
                className={cn(
                  "kit-focus-ring cursor-pointer rounded-sm px-sm py-xxs text-small",
                  choice.effort === e.id ? "bg-selected-wash text-fg" : "text-fg-muted hover:bg-hover-wash",
                )}
              >
                {e.label}
              </button>
            ))}
          </fieldset>
        ) : null}
      </div>
    </Popover>
  );
}
