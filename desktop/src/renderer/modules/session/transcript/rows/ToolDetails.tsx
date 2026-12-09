import { DiffBlock } from "../../../../../kit";
import { displayView, type TranscriptItemVM } from "../../../../data";
import { FileBadge } from "../../../../markdown";
import { parseUnifiedDiff } from "../diffModel";
import { defaultToolResultRegistry, parseMcpToolName, type ToolResultContext } from "../renderers";
import type { RowSpec } from "../rowSpec";
import { OutputBlock, useFullText } from "./OutputBlock";

/** `path:line:text` lines of a search or `path` lines of a listing as badges. */
function EntryList({ text, withLines }: { readonly text: string; readonly withLines: boolean }) {
  const entries = text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean)
    .slice(0, 200);
  return (
    <ul className="m-0 flex list-none flex-wrap gap-xs p-0">
      {entries.map((entry) => {
        const m = withLines ? /^(.+?):(\d+)(?::|$)/.exec(entry) : null;
        return (
          <li key={entry} className="min-w-0 max-w-full">
            <FileBadge path={m?.[1] ?? entry} lines={m?.[2]} />
          </li>
        );
      })}
    </ul>
  );
}

function Body({ item, spec, text }: { readonly item: TranscriptItemVM; readonly spec: RowSpec; readonly text: string }) {
  const view = displayView(item);
  switch (spec.verb) {
    case "edited":
    case "created": {
      const lines = parseUnifiedDiff(text);
      if (lines.length > 0) return <DiffBlock filePath={spec.path || view.title || "diff"} lines={lines} />;
      return text ? <OutputBlock code={text} label="output" language="text" /> : null;
    }
    case "ran": {
      const command = spec.command ? `$ ${spec.command}` : "";
      const code = [command, text].filter(Boolean).join("\n\n");
      return code ? <OutputBlock code={code} label="shell" language="text" /> : null;
    }
    case "searched":
      return text ? <EntryList text={text} withLines /> : null;
    case "listed":
      return text ? <EntryList text={text} withLines={false} /> : null;
    case "subagent":
      // The subagent's final report; its description is already the row's object.
      return text ? <OutputBlock code={text} label="result" language="text" /> : null;
    case "fetched":
      return (
        <div className="flex flex-col gap-sm">
          {spec.url ? <span className="break-all font-mono text-code-small text-fg">{spec.url}</span> : null}
          {text ? <OutputBlock code={text} label="output" language="text" /> : null}
        </div>
      );
    default: {
      const toolName = spec.toolName || item.metadata.tool;
      const ctx: ToolResultContext = {
        toolName,
        mcp: parseMcpToolName(toolName),
        status: item.metadata.status,
        text,
        input: view.input || undefined,
        atMs: Date.parse(item.updatedAt) || undefined,
      };
      const renderer = text || item.metadata.status === "failed" ? defaultToolResultRegistry.resolve(ctx) : null;
      return (
        <div className="flex flex-col gap-sm">
          {view.input ? <OutputBlock code={view.input} label="input" language="json" /> : null}
          {renderer ? renderer.render(ctx) : text ? <OutputBlock code={text} label="output" language={looksJson(text) ? "json" : "text"} /> : null}
        </div>
      );
    }
  }
}

const looksJson = (text: string): boolean => /^\s*[{[]/.test(text);

/** What a row shows when opened (the Output card, a diff or a terminal). */
export function ToolDetails({ item, spec }: { readonly item: TranscriptItemVM; readonly spec: RowSpec }) {
  const view = displayView(item);
  const full = useFullText(item);
  return (
    <div className="flex min-w-0 flex-col gap-sm py-xs">
      <Body item={item} spec={spec} text={full.text ?? view.text} />
      {full.offer}
    </div>
  );
}

/** True when the row has something to open. */
export function hasDetails(item: TranscriptItemVM, spec: RowSpec): boolean {
  if (spec.warning || spec.verb === "deleted" || spec.verb === "plan") return false;
  const view = displayView(item);
  // A subagent opens only to its report; the description it was given is the row itself.
  if (spec.verb === "subagent") return view.text !== "";
  return view.text !== "" || view.input !== "" || spec.command !== "";
}
