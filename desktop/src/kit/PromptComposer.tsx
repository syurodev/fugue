import { Paperclip, Plus, X } from "lucide-react";
import type { KeyboardEvent, ReactNode, Ref, TextareaHTMLAttributes } from "react";
import { Banner } from "./Banner";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupTextarea } from "./input-group";
import { MORPH_ICONS, MorphingIcon } from "./MorphingIcon";

export interface ComposerAttachment {
  id: string;
  label: string;
}

export interface PromptComposerProps {
  value: string;
  onValueChange: (value: string) => void;
  onSubmit: (value: string) => void;
  onStop?: () => void;
  onAttach?: () => void;
  onRemoveAttachment?: (id: string) => void;
  attachments?: readonly ComposerAttachment[];
  chipsSlot?: ReactNode;
  trailingSlot?: ReactNode;
  placeholder?: string;
  error?: string;
  /** A neutral note above the input (an effort reset by a model change); cleared by the owner. */
  notice?: string;
  /** A live status above the input (subagents running in the background); unlike a note it is a control the owner keeps up to date. */
  statusSlot?: ReactNode;
  streaming?: boolean;
  /** The first send is starting a session: the send button shows a spinner. */
  sending?: boolean;
  autoFocus?: boolean;
  /** Runs before Enter is handled; call `preventDefault` to take the key (prompt history uses it). */
  onTextKeyDown?: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  /** A floating panel anchored above the input (the slash command menu). */
  menuSlot?: ReactNode;
  /** ARIA attributes of the textarea for the panel in `menuSlot`. */
  textAria?: Pick<
    TextareaHTMLAttributes<HTMLTextAreaElement>,
    "role" | "aria-expanded" | "aria-controls" | "aria-activedescendant" | "aria-autocomplete" | "aria-haspopup"
  >;
  /** An IME composition started (`true`) or ended (`false`) in the textarea. */
  onComposingChange?: (composing: boolean) => void;
  /** The caret index after an edit, key, click or selection change; undefined while a range is selected. */
  onCaretChange?: (caret: number | undefined) => void;
  /** The textarea, for an owner that moves the caret. */
  textareaRef?: Ref<HTMLTextAreaElement>;
  disabled?: boolean;
  sendDisabled?: boolean;
  className?: string;
}

/** Enter sends, Shift+Enter adds a line, and nothing is sent while an IME composes (isComposing, or keyCode 229 on Telex and IBus). */
export function isSubmitKey(event: { key: string; shiftKey: boolean; keyCode: number; nativeEvent: { isComposing: boolean } }): boolean {
  return event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing && event.keyCode !== 229;
}

/**
 * The Prompt Input recipe on the shadcn input group: a form holding an input group, whose textarea grows to a
 * limit and then scrolls. The block-start addon is the attachments row, the block-end addon holds the attach
 * button, the chips and the send or stop button. Enter, IME and history handling are the app's own.
 */
export function PromptComposer({
  value,
  onValueChange,
  onSubmit,
  onStop,
  onAttach,
  onRemoveAttachment,
  attachments = [],
  chipsSlot,
  trailingSlot,
  placeholder = "Ask Fugue to inspect, edit, or run a task...",
  error,
  notice,
  statusSlot,
  streaming = false,
  sending = false,
  autoFocus = false,
  onTextKeyDown,
  menuSlot,
  textAria,
  onComposingChange,
  onCaretChange,
  textareaRef,
  disabled = false,
  sendDisabled = false,
  className,
}: PromptComposerProps) {
  const canSend = !disabled && !sendDisabled && !sending && value.trim().length > 0;

  const submit = () => {
    if (streaming || !canSend) return;
    onSubmit(value);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    onTextKeyDown?.(event);
    if (event.defaultPrevented) return;
    if (isSubmitKey(event)) {
      event.preventDefault();
      submit();
    }
  };

  const reportCaret = (el: HTMLTextAreaElement) => onCaretChange?.(el.selectionStart === el.selectionEnd ? el.selectionStart : undefined);

  return (
    <form
      className={`relative flex w-full flex-col gap-sm ${className ?? ""}`.trim()}
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      {menuSlot}
      {error ? <Banner kind="danger" message={error} /> : null}
      {notice && !error ? <Banner kind="info" message={notice} /> : null}
      {statusSlot}

      {/* The recipe fades a group that holds any disabled control; an empty prompt only disables Send, which must not fade the card. */}
      <InputGroup
        className={`rounded-xl border-border-subtle bg-surface-base has-disabled:bg-surface-base has-disabled:opacity-100 dark:has-disabled:bg-surface-base has-[[data-slot=input-group-control]:focus-visible]:border-focus-border has-[[data-slot=input-group-control]:focus-visible]:ring-1 ${disabled ? "opacity-[var(--opacity-disabled)]" : ""}`.trim()}
      >
        {attachments.length > 0 ? (
          <InputGroupAddon align="block-start" data-part="composer-attachments" className="flex-wrap gap-xs">
            {attachments.map((item) => (
              <span
                key={item.id}
                className="inline-flex min-h-[var(--control-xs)] items-center gap-xs rounded-full border border-border-subtle bg-fill-soft px-md text-small font-normal text-fg"
              >
                <Paperclip className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />
                <span className="max-w-[200px] truncate">{item.label}</span>
                {onRemoveAttachment ? (
                  <button
                    type="button"
                    aria-label={`Remove ${item.label}`}
                    onClick={() => onRemoveAttachment(item.id)}
                    className="kit-focus-ring inline-flex cursor-pointer items-center rounded-full text-icon-muted hover:text-fg"
                  >
                    <X className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
                  </button>
                ) : null}
              </span>
            ))}
          </InputGroupAddon>
        ) : null}

        <InputGroupTextarea
          value={value}
          placeholder={placeholder}
          disabled={disabled}
          autoFocus={autoFocus}
          rows={1}
          ref={textareaRef}
          onChange={(event) => {
            onValueChange(event.target.value);
            reportCaret(event.target);
          }}
          onKeyDown={handleKeyDown}
          onKeyUp={(event) => reportCaret(event.currentTarget)}
          onClick={(event) => reportCaret(event.currentTarget)}
          onSelect={(event) => reportCaret(event.currentTarget)}
          onCompositionStart={() => onComposingChange?.(true)}
          onCompositionEnd={() => onComposingChange?.(false)}
          {...textAria}
          className="max-h-[calc(8*1.45em+var(--space-lg))] min-h-[calc(2*1.45em)] overflow-y-auto focus-visible:outline-none px-lg pt-lg pb-0 font-sans text-body text-fg placeholder:text-placeholder md:text-body"
        />

        <InputGroupAddon align="block-end" className="gap-xs px-lg pt-xs pb-lg">
          {onAttach ? (
            <InputGroupButton size="icon-xs" aria-label="Attach file" title="Attach file" disabled={disabled} onClick={onAttach}>
              <Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
            </InputGroupButton>
          ) : null}
          <div data-part="composer-chip-row" className="flex min-w-0 flex-1 flex-wrap items-center gap-xs">
            {chipsSlot}
          </div>
          {trailingSlot}
          <InputGroupButton
            type={streaming ? "button" : "submit"}
            variant="primary"
            size="icon-sm"
            className="ml-auto rounded-full!"
            aria-label={streaming ? "Stop response" : "Send prompt"}
            title={streaming ? "Stop" : "Send (Enter)"}
            busy={!streaming && sending}
            disabled={streaming ? false : !canSend}
            onClick={streaming ? onStop : undefined}
          >
            <MorphingIcon
              icon={streaming ? MORPH_ICONS.stop : MORPH_ICONS.send}
              className={streaming ? "size-[var(--icon-xs)] fill-current" : "size-[var(--icon-sm)]"}
            />
          </InputGroupButton>
        </InputGroupAddon>
      </InputGroup>
    </form>
  );
}
