// The response pane until S1f builds the real one (FUG-352): the status line and the raw text, nothing else. The text is shown as text
// whatever it is (HTML, SVG and script included), with every control and bidi character made visible. The environment on the line is
// the one the exchange started with, not the one chosen now.

import { ScrollArea, Spinner } from "../../../../kit";
import { visibleText } from "../../../data";
import { isRunning, RAW_TEXT_LIMIT, type RunState } from "./model/sendModel";

/** Raw text with its line breaks and tabs kept and every other control or bidi character shown as `<U+XXXX>`. */
export function rawText(text: string): string {
  return text
    .split(/(\n|\t)/)
    .map((piece) => (piece === "\n" || piece === "\t" ? piece : visibleText(piece, RAW_TEXT_LIMIT)))
    .join("");
}

function statusLine(run: RunState): string {
  const parts: string[] = [];
  if (run.statusCode > 0) parts.push(`${run.statusCode}${run.statusText === "" ? "" : ` ${visibleText(run.statusText, 80)}`}`);
  if (run.phase === "done") parts.push(`${run.totalMs} ms`, `${run.bytesReceived} B`);
  return parts.join(" · ");
}

export function ResponsePlaceholder({ run }: { readonly run: RunState }) {
  const running = isRunning(run);
  // A refusal before anything went out has nothing to show: the notice next to Send says why.
  const nothingSent = run.phase === "failed" && run.statusCode === 0 && run.text === "" && run.envName === "";
  return (
    <section data-part="api-response" aria-label="Response" className="flex min-h-40 flex-1 flex-col gap-sm border-t border-border-subtle pt-md">
      <div className="flex min-w-0 items-center gap-sm">
        <h3 className="m-0 text-label text-fg">Response</h3>
        {running ? <Spinner size="sm" label="Waiting for the response" /> : null}
        <span data-part="api-status-line" role="status" className="min-w-0 truncate text-small text-fg-muted">
          {run.phase === "idle" ? "Nothing sent yet." : nothingSent ? "Not sent." : running && run.statusCode === 0 ? "Sending…" : statusLine(run)}
        </span>
        {run.envName !== "" && run.phase !== "idle" && !nothingSent ? (
          <span className="ml-auto shrink-0 text-caption text-fg-subtle">Sent with {visibleText(run.envName, 60)}</span>
        ) : null}
      </div>
      {run.phase === "idle" || nothingSent ? null : (
        <figure aria-label="Raw response text" className="m-0 flex min-h-0 flex-1 flex-col">
          <ScrollArea className="min-h-0 flex-1 rounded-md bg-fill-soft">
            <pre data-part="api-response-text" className="m-0 whitespace-pre-wrap break-all p-md font-mono text-code-small text-fg">
              {rawText(run.text)}
              {run.truncated ? "\n… the rest of the response was not kept." : ""}
            </pre>
          </ScrollArea>
        </figure>
      )}
    </section>
  );
}
