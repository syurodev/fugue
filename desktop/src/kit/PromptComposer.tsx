import { Code, Link2, ListOrdered, Plus, X } from "lucide-react";
import { type ClipboardEvent, type DragEvent, type KeyboardEvent, type ReactNode, type Ref, type TextareaHTMLAttributes, useRef, useState } from "react";
import { Banner } from "./Banner";
import { FileTypeIcon } from "./FileTypeIcon";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupTextarea } from "./input-group";
import { MORPH_ICONS, MorphingIcon } from "./MorphingIcon";
import { applyInlineFormat, continueListOnNewline, createLongPasteFile, type InlineFormatKind, shouldConvertLongPasteToFile } from "./promptEditorModel";

export interface ComposerAttachment {
  id: string;
  label: string;
  sizeLabel?: string;
  previewUrl?: string;
}

export interface PromptComposerProps {
  value: string;
  onValueChange: (value: string) => void;
  onSubmit: (value: string) => void;
  onStop?: () => void;
  onAttach?: () => void;
  onFilesAdded?: (files: readonly File[]) => void;
  canAttachTextFiles?: boolean;
  accept?: string;
  onRemoveAttachment?: (id: string) => void;
  attachments?: readonly ComposerAttachment[];
  chipsSlot?: ReactNode;
  trailingSlot?: ReactNode;
  /** Optional header strip nested above the composer card inside an outer tray. */
  headerSlot?: ReactNode;
  placeholder?: string;
  error?: string;
  /** A neutral note above the input (an effort reset by a model change); cleared by the owner. */
  notice?: string;
  /** A live status above the input (subagents running in the background); unlike a note it is a control the owner keeps up to date. */
  statusSlot?: ReactNode;
  streaming?: boolean;
  /** Allows submitting follow-up input (steer or queue) while `streaming` is true, showing Stop beside Send. */
  canSubmitWhileStreaming?: boolean;
  streamingSubmitLabel?: string;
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

/** Esc stops streaming when no IME is composing and no selection bubble is being dismissed. */
export function shouldEscStopStreaming(input: {
  readonly key: string;
  readonly isComposing: boolean;
  readonly keyCode: number;
  readonly hasSelection: boolean;
  readonly streaming: boolean;
}): boolean {
  if (input.key !== "Escape" || input.isComposing || input.keyCode === 229) return false;
  if (input.hasSelection) return false;
  return input.streaming;
}

/** Enter sends, Shift+Enter adds a line, and nothing is sent while an IME composes (isComposing, or keyCode 229 on Telex and IBus). */
export function isSubmitKey(event: { key: string; shiftKey: boolean; keyCode: number; nativeEvent: { isComposing: boolean } }): boolean {
  return event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing && event.keyCode !== 229;
}

export function extractClipboardFiles(data: Pick<DataTransfer, "items"> | null | undefined): File[] {
  if (!data?.items) return [];
  const files: File[] = [];
  for (const item of Array.from(data.items)) {
    if (item.kind !== "file") continue;
    const file = item.getAsFile();
    if (file) files.push(file);
  }
  return files;
}

export function hasDraggedFiles(data: Pick<DataTransfer, "types"> | null | undefined): boolean {
  return Array.from(data?.types ?? []).includes("Files");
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
  onFilesAdded,
  canAttachTextFiles = false,
  accept,
  onRemoveAttachment,
  attachments = [],
  chipsSlot,
  trailingSlot,
  headerSlot,
  placeholder = "Ask Fugue to inspect, edit, or run a task...",
  error,
  notice,
  statusSlot,
  streaming = false,
  canSubmitWhileStreaming = false,
  streamingSubmitLabel,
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
  const canSend = !disabled && !sendDisabled && !sending && (value.trim().length > 0 || attachments.length > 0);
  const showSubmitWhileStreaming = streaming && canSubmitWhileStreaming && canSend;
  const showStop = streaming && !showSubmitWhileStreaming;
  const [dragging, setDragging] = useState(false);
  const [selection, setSelection] = useState<{ start: number; end: number } | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const localTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const dragDepthRef = useRef(0);

  const setMergedTextareaRef = (el: HTMLTextAreaElement | null) => {
    localTextareaRef.current = el;
    if (typeof textareaRef === "function") {
      textareaRef(el);
    } else if (textareaRef && "current" in textareaRef) {
      (textareaRef as { current: HTMLTextAreaElement | null }).current = el;
    }
  };

  const syncSelection = (el: HTMLTextAreaElement) => {
    const start = el.selectionStart;
    const end = el.selectionEnd;
    onCaretChange?.(start === end ? start : undefined);
    setSelection(start !== null && end !== null && end > start ? { start, end } : null);
  };

  const restoreRange = (start: number, end: number) => {
    const apply = () => {
      const el = localTextareaRef.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(start, end);
      onCaretChange?.(start === end ? start : undefined);
    };
    if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(apply);
    } else {
      apply();
    }
  };

  const applyFormat = (kind: InlineFormatKind) => {
    if (!selection || disabled) return;
    const next = applyInlineFormat(value, selection.start, selection.end, kind);
    onValueChange(next.value);
    setSelection(next.selectionEnd > next.selectionStart ? { start: next.selectionStart, end: next.selectionEnd } : null);
    restoreRange(next.selectionStart, next.selectionEnd);
  };

  const submit = () => {
    if ((streaming && !canSubmitWhileStreaming) || !canSend) return;
    onSubmit(value);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    onTextKeyDown?.(event);
    if (event.defaultPrevented) return;
    if (event.key === "Escape" && !event.nativeEvent.isComposing && event.keyCode !== 229) {
      if (selection !== null) {
        event.preventDefault();
        setSelection(null);
        return;
      }
      if (
        shouldEscStopStreaming({ key: event.key, isComposing: event.nativeEvent.isComposing, keyCode: event.keyCode, hasSelection: false, streaming }) &&
        onStop
      ) {
        event.preventDefault();
        onStop();
        return;
      }
    }
    if (event.key === "Enter" && event.shiftKey && !event.nativeEvent.isComposing && event.keyCode !== 229) {
      const el = event.currentTarget;
      const continued = continueListOnNewline(value, el.selectionStart, el.selectionEnd);
      if (continued) {
        event.preventDefault();
        onValueChange(continued.value);
        setSelection(null);
        restoreRange(continued.selectionStart, continued.selectionEnd);
        return;
      }
    }
    if (isSubmitKey(event)) {
      event.preventDefault();
      submit();
    }
  };

  const handlePaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    if (!onFilesAdded || disabled) return;
    const files = extractClipboardFiles(event.clipboardData);
    if (files.length > 0) {
      if (event.clipboardData.getData("text/plain") === "") {
        event.preventDefault();
      }
      onFilesAdded(files);
      return;
    }
    if (!canAttachTextFiles) return;
    const plainText = event.clipboardData?.getData("text/plain") ?? "";
    if (shouldConvertLongPasteToFile(plainText)) {
      event.preventDefault();
      onFilesAdded([
        createLongPasteFile(
          plainText,
          attachments.map((a) => a.label),
        ),
      ]);
    }
  };

  const handleDragEnter = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled || !hasDraggedFiles(event.dataTransfer)) return;
    event.preventDefault();
    dragDepthRef.current += 1;
    setDragging(true);
  };

  const handleDragOver = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled || !hasDraggedFiles(event.dataTransfer)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
  };

  const handleDragLeave = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled || dragDepthRef.current <= 0) return;
    event.preventDefault();
    dragDepthRef.current -= 1;
    if (dragDepthRef.current === 0) setDragging(false);
  };

  const handleDrop = (event: DragEvent<HTMLFieldSetElement>) => {
    if (!onFilesAdded || disabled) return;
    const files = Array.from(event.dataTransfer?.files ?? []);
    dragDepthRef.current = 0;
    setDragging(false);
    if (files.length === 0) return;
    event.preventDefault();
    onFilesAdded(files);
  };

  const triggerAttach = () => {
    if (onAttach) {
      onAttach();
      return;
    }
    fileInputRef.current?.click();
  };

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
      {onFilesAdded ? (
        <input
          ref={fileInputRef}
          type="file"
          multiple
          accept={accept}
          disabled={disabled}
          className="sr-only"
          aria-label="Choose attachment files"
          onChange={(event) => {
            const files = Array.from(event.target.files ?? []);
            if (files.length > 0) onFilesAdded(files);
            event.target.value = "";
          }}
        />
      ) : null}

      {/* The recipe fades a group that holds any disabled control; an empty prompt only disables Send, which must not fade the card. */}
      {(() => {
        const hasHeader = Boolean(headerSlot);
        const inputGroup = (
          <InputGroup
            onDragEnter={handleDragEnter}
            onDragOver={handleDragOver}
            onDragLeave={handleDragLeave}
            onDrop={handleDrop}
            className={`relative ${hasHeader ? "rounded-[calc(var(--radius-2xl)-2px)] shadow-none" : "rounded-2xl shadow-xs"} border-border-subtle bg-surface-base has-disabled:bg-surface-base has-disabled:opacity-100 dark:has-disabled:bg-surface-base has-[[data-slot=input-group-control]:focus-visible]:border-focus-border has-[[data-slot=input-group-control]:focus-visible]:ring-1 ${dragging ? "border-focus-border ring-1 ring-focus-border" : ""} ${disabled ? "opacity-[var(--opacity-disabled)]" : ""}`.trim()}
          >
            {!disabled && selection !== null && selection.end > selection.start ? (
              <div
                data-part="composer-format-bubble"
                role="toolbar"
                aria-label="Format selection"
                className="absolute -top-9 left-lg z-20 inline-flex items-center gap-0.5 rounded-full border border-border-subtle bg-surface-raised px-1.5 py-0.5 shadow-md"
              >
                <button
                  type="button"
                  aria-label="Format as link"
                  title="Link"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => applyFormat("link")}
                  className="kit-focus-ring inline-flex size-6 cursor-pointer items-center justify-center rounded-full text-icon-muted hover:bg-hover-wash hover:text-fg"
                >
                  <Link2 className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
                </button>
                <button
                  type="button"
                  aria-label="Bold"
                  title="Bold"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => applyFormat("bold")}
                  className="kit-focus-ring inline-flex size-6 cursor-pointer items-center justify-center rounded-full text-small font-bold text-icon-muted hover:bg-hover-wash hover:text-fg"
                >
                  B
                </button>
                <button
                  type="button"
                  aria-label="Italic"
                  title="Italic"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => applyFormat("italic")}
                  className="kit-focus-ring inline-flex size-6 cursor-pointer items-center justify-center rounded-full font-serif text-small italic text-icon-muted hover:bg-hover-wash hover:text-fg"
                >
                  I
                </button>
                <button
                  type="button"
                  aria-label="Code"
                  title="Code"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => applyFormat("code")}
                  className="kit-focus-ring inline-flex size-6 cursor-pointer items-center justify-center rounded-full text-icon-muted hover:bg-hover-wash hover:text-fg"
                >
                  <Code className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
                </button>
                <button
                  type="button"
                  aria-label="Numbered list"
                  title="Numbered list"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => applyFormat("list")}
                  className="kit-focus-ring inline-flex size-6 cursor-pointer items-center justify-center rounded-full text-icon-muted hover:bg-hover-wash hover:text-fg"
                >
                  <ListOrdered className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
                </button>
              </div>
            ) : null}
            {dragging ? (
              <div
                data-part="composer-drop-overlay"
                className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-2xl bg-surface-base/90 text-small font-medium text-fg"
              >
                Drop files to attach
              </div>
            ) : null}
            {attachments.length > 0 ? (
              <InputGroupAddon align="block-start" data-part="composer-attachments" className="flex-wrap gap-xs px-lg pt-md pb-0">
                {attachments.map((item) => (
                  <span
                    key={item.id}
                    className="inline-flex min-h-[var(--control-xs)] items-center gap-1.5 rounded-xl border border-border-subtle bg-surface-raised/80 px-2.5 text-small font-normal text-fg"
                  >
                    {item.previewUrl ? (
                      <img src={item.previewUrl} alt={item.label} className="size-5 rounded-sm object-cover" />
                    ) : (
                      <FileTypeIcon name={item.label} size="sm" />
                    )}
                    <span className="max-w-[200px] truncate font-medium">{item.label}</span>
                    {item.sizeLabel ? <span className="text-micro text-fg-muted">{item.sizeLabel}</span> : null}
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
              ref={setMergedTextareaRef}
              onChange={(event) => {
                onValueChange(event.target.value);
                syncSelection(event.target);
              }}
              onKeyDown={handleKeyDown}
              onKeyUp={(event) => syncSelection(event.currentTarget)}
              onClick={(event) => syncSelection(event.currentTarget)}
              onSelect={(event) => syncSelection(event.currentTarget)}
              onBlur={() => setSelection(null)}
              onPaste={handlePaste}
              onCompositionStart={() => onComposingChange?.(true)}
              onCompositionEnd={() => onComposingChange?.(false)}
              {...textAria}
              className="max-h-[240px] min-h-[calc(1.45em+var(--space-md))] overflow-y-auto focus-visible:outline-none px-lg pt-md pb-0 font-sans text-body text-fg placeholder:text-placeholder md:text-body"
            />

            <InputGroupAddon align="block-end" className="gap-xs px-md pt-xs pb-md">
              {onAttach || onFilesAdded ? (
                <>
                  <InputGroupButton size="icon-xs" aria-label="Attach file" title="Attach file" disabled={disabled} onClick={triggerAttach}>
                    <Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
                  </InputGroupButton>
                  <span aria-hidden className="mx-0.5 h-3.5 w-px shrink-0 bg-border-subtle" />
                </>
              ) : null}
              <div data-part="composer-chip-row" className="flex min-w-0 flex-1 flex-nowrap items-center gap-xs overflow-hidden">
                {chipsSlot}
              </div>
              {trailingSlot}
              <InputGroupButton
                type={showStop ? "button" : "submit"}
                variant="primary"
                size="icon-sm"
                className="ml-auto rounded-full!"
                aria-label={showStop ? "Stop response" : streaming ? (streamingSubmitLabel ?? "Send prompt") : "Send prompt"}
                title={showStop ? "Stop" : streaming ? (streamingSubmitLabel ?? "Send (Enter)") : "Send (Enter)"}
                busy={!showStop && sending}
                disabled={showStop ? false : !canSend}
                onClick={showStop ? onStop : undefined}
              >
                <MorphingIcon
                  icon={showStop ? MORPH_ICONS.stop : MORPH_ICONS.send}
                  className={showStop ? "size-[var(--icon-xs)] fill-current" : "size-[var(--icon-sm)]"}
                />
              </InputGroupButton>
            </InputGroupAddon>
          </InputGroup>
        );
        if (!hasHeader) return inputGroup;
        return (
          <div data-part="composer-tray" className="rounded-2xl border border-border-subtle bg-surface-raised/60 p-[2px] shadow-xs">
            <div data-part="composer-header" className="flex min-h-[30px] items-center justify-between gap-sm px-md py-xs text-small text-fg-muted">
              {headerSlot}
            </div>
            {inputGroup}
          </div>
        );
      })()}
    </form>
  );
}
