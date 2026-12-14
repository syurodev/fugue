import { useMemo } from "react";
import { VirtualList } from "../../../kit";
import { LiveDots } from "./transcript/rows/LiveDots";
import { UserRow } from "./transcript/rows/MessageRows";
import type { SubagentRun } from "./transcript/subagentSlotModel";
import { buildSubagentTranscriptRows, type SubagentTranscriptRow } from "./transcript/subagentTranscriptModel";
import { TranscriptRowView } from "./transcript/TranscriptRowView";

const ESTIMATED_ROW_PX = 72;

function Row({ row }: { readonly row: SubagentTranscriptRow }) {
  switch (row.type) {
    case "model":
      return (
        <p data-part="subagent-model" className="m-0 text-small text-fg-muted">
          Model <span className="text-fg">{row.label}</span>
        </p>
      );
    case "live":
      return <LiveDots />;
    case "empty":
      return (
        <p data-part="subagent-empty" className="m-0 py-sm text-small text-fg-muted">
          {row.active ? "Waiting for the subagent's first message" : "No transcript steps recorded"}
        </p>
      );
    case "user":
      // The prompt is long more often than not: it is cut like a long message, with Show more.
      return <UserRow item={row.item} clamp />;
    default:
      return <TranscriptRowView row={row} />;
  }
}

/**
 * A subagent's Transcript view: the same rows as the main transcript (user bubble, collapsed work groups, messages)
 * built from the run's prompt and children, in a virtual list that follows the tail while the run works and
 * offers `Jump to latest` once the user scrolls up. Rows arriving never take focus, and the log is not announced.
 */
export function SubagentTranscriptView({ run }: { readonly run: SubagentRun }) {
  const active = run.phase === "running" || run.phase === "background";
  const rows = useMemo(
    () => buildSubagentTranscriptRows({ item: run.item, prompt: run.prompt, output: run.output, children: run.children, active }),
    [run.item, run.prompt, run.output, run.children, active],
  );
  return (
    <VirtualList
      ariaLabel="Subagent transcript"
      role="log"
      ariaLive="off"
      items={rows}
      getItemKey={(row) => row.key}
      estimateSize={() => ESTIMATED_ROW_PX}
      layout="centered"
      followBottom={active}
      jumpLabel="Jump to latest"
      gapClassName="pb-lg"
      renderItem={(row) => <Row row={row} />}
    />
  );
}
