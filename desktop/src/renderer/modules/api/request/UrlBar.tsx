// The URL bar (FUG-352, api-client.mdx §10): the method, the URL with its `{{variables}}` drawn and described on hover, and Send, which
// becomes Cancel while an exchange runs. The URL line is the kit's one-line code input, so it is the same editor as the body.

import { Send, Square } from "lucide-react";
import { Button, CodeLine, Select, type SelectOption, type TemplateVariables, Tooltip } from "../../../../kit";
import { METHODS } from "./model/draftOps";

const ICON = "size-[var(--icon-sm)]";

export interface UrlBarProps {
  readonly method: string;
  readonly url: string;
  readonly onMethod: (method: string) => void;
  readonly onUrl: (url: string) => void;
  readonly variables: TemplateVariables;
  readonly running: boolean;
  readonly onSend: () => void;
  readonly onCancel: () => void;
}

export function UrlBar({ method, url, onMethod, onUrl, variables, running, onSend, onCancel }: UrlBarProps) {
  // A file may hold a method the list does not: it stays selectable instead of silently turning into GET.
  const options: SelectOption[] = (METHODS.includes(method) ? METHODS : [method, ...METHODS]).map((m) => ({ value: m, label: m }));
  return (
    <div data-part="api-url-bar" className="flex items-center gap-sm">
      <div className="w-[116px] shrink-0">
        <Select aria-label="Method" block alignItemWithTrigger={false} options={options} value={method} onValueChange={(next) => next && onMethod(next)} />
      </div>
      <div className="flex h-[var(--control-md)] min-w-0 flex-1 items-center rounded-md bg-fill-soft px-lg focus-within:outline focus-within:outline-[var(--focus-stroke)] focus-within:outline-focus-border">
        <CodeLine
          aria-label="Request URL"
          value={url}
          onChange={onUrl}
          onSubmit={onSend}
          onModEnter={onSend}
          suggestions={[]}
          languageFile="url.txt"
          placeholder="https://example.com/{{path}}"
          variables={variables}
        />
      </div>
      {/* One button for both: focus stays on it when Send turns into Cancel, so a keyboard user can press it again to stop. */}
      <Tooltip content={running ? "Cancel the request" : "Send the request"} shortcut={running ? "Esc" : "Mod+Enter"} side="bottom">
        <Button
          variant={running ? "bordered" : "primary"}
          icon={running ? <Square className={ICON} strokeWidth={1.5} aria-hidden /> : <Send className={ICON} strokeWidth={1.5} aria-hidden />}
          onClick={running ? onCancel : onSend}
        >
          {running ? "Cancel" : "Send"}
        </Button>
      </Tooltip>
    </div>
  );
}
