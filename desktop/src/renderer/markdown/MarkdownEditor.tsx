// The one place that edits markdown. Today it is a plain text area with a Write
// and a Preview tab, and the text goes in and out untouched: `onChange` gets
// exactly what the user typed, and `value` is shown as it is, so a body with
// CRLF, a missing final newline or odd fences round-trips byte for byte.
//
// This is the seam for a richer editor (the Note and KB modules, ADR pending).
// Swap the implementation behind this interface only if the replacement keeps
// that guarantee: markdown in, the same markdown out, no normalising.
// Preview shows the text as untrusted: it may come from an agent.

import { useState } from "react";
import { cn, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger, Textarea } from "../../kit";
import { MarkdownView } from "./MarkdownView";

export interface MarkdownEditorProps {
  /** The markdown text, shown as it is. */
  readonly value: string;
  /** Called with the new text exactly as typed. */
  readonly onChange: (value: string) => void;
  readonly placeholder?: string;
  readonly "aria-label"?: string;
  readonly id?: string;
  readonly disabled?: boolean;
  readonly invalid?: boolean;
  /** Height of the text area in text lines. */
  readonly minRows?: number;
}

// Same fill, hover and focus as the kit's TextField, so a form mixes both without a style break.
const FIELD =
  "rounded-md border-transparent bg-fill-soft px-lg py-md font-mono text-code-small text-fg shadow-none transition-colors duration-[var(--duration-snappy)] " +
  "placeholder:text-placeholder hover:bg-fill-soft-hover focus-visible:border-transparent focus-visible:bg-canvas-bg focus-visible:ring-0 " +
  "focus-visible:outline focus-visible:outline-[var(--focus-stroke)] focus-visible:outline-focus-border dark:bg-fill-soft dark:hover:bg-fill-soft-hover dark:focus-visible:bg-canvas-bg";

/** The Write tab: a text area that hands the text through untouched. */
export function MarkdownTextarea({ value, onChange, placeholder, id, disabled, invalid, minRows = 8, ...rest }: MarkdownEditorProps) {
  return (
    <Textarea
      id={id}
      aria-label={rest["aria-label"]}
      aria-invalid={invalid ? true : undefined}
      disabled={disabled}
      placeholder={placeholder}
      rows={minRows}
      spellCheck={false}
      className={cn(FIELD, "resize-y")}
      value={value}
      onChange={(event) => onChange(event.target.value)}
    />
  );
}

export function MarkdownEditor(props: MarkdownEditorProps) {
  const [tab, setTab] = useState<"write" | "preview">("write");
  return (
    <ShadcnTabs value={tab} onValueChange={(next) => (next === "write" || next === "preview") && setTab(next)} className="gap-sm">
      <ShadcnTabsList variant="line" className="h-7 gap-md p-0">
        <ShadcnTabsTrigger value="write" className="flex-none px-0 text-small">
          Write
        </ShadcnTabsTrigger>
        <ShadcnTabsTrigger value="preview" className="flex-none px-0 text-small">
          Preview
        </ShadcnTabsTrigger>
      </ShadcnTabsList>
      <ShadcnTabsContent value="write">
        <MarkdownTextarea {...props} />
      </ShadcnTabsContent>
      <ShadcnTabsContent value="preview">
        <div className="rounded-md bg-fill-soft px-lg py-md" data-testid="markdown-editor-preview" style={{ minHeight: `${(props.minRows ?? 8) * 1.25}rem` }}>
          {props.value.trim() === "" ? (
            <p className="m-0 text-small text-fg-subtle">Nothing to preview.</p>
          ) : (
            <MarkdownView text={props.value} trust="untrusted" />
          )}
        </div>
      </ShadcnTabsContent>
    </ShadcnTabs>
  );
}
