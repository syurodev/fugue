import { type ReactNode, useMemo, useState } from "react";
import { CodeBlock, PromptComposer, SlotContainer, ThinkingBlock, ToolCallCard, VirtualList } from "../../../kit";
import { type SlotProps, useSlotChrome } from "../../slot";

const TRANSCRIPT_SNIPPET = `export function windowBrowserOptions(
  outDir: string,
  platform: NodeJS.Platform,
) {
  return platform === "darwin"
    ? { titleBarStyle: "hiddenInset" as const }
    : { frame: false };
}`;

interface TranscriptEntry {
  readonly id: string;
  readonly render: () => ReactNode;
}

function SessionTranscriptList({ snippet }: { readonly snippet: string }) {
  const entries = useMemo<readonly TranscriptEntry[]>(
    () => [
      {
        id: "msg-user-1",
        render: () => (
          <div className="flex justify-end">
            <div className="max-w-[90%] rounded-lg bg-surface-raised px-4 py-3 text-body text-fg">
              Implement the Electron App Frame with macOS hiddenInset, Linux CSD controls, collapsible sidebar, and multi-pane SlotGrid.
            </div>
          </div>
        ),
      },
      {
        id: "thinking-1",
        render: () => (
          <ThinkingBlock title="Thought process · Mapped Gio appwin chrome tokens" durationLabel="6s" defaultOpen={false}>
            Checked ui/internal/appwin/slotshell.go and desktop/src/kit/tokens.css so AppBg, CanvasBg islands, and 4px gutters match cleanly.
          </ThinkingBlock>
        ),
      },
      {
        id: "tool-1",
        render: () => <ToolCallCard name="write_file" status="success" summary="windowManager.ts — IPC senderFrame guard" durationLabel="42ms" />,
      },
      {
        id: "assistant-1",
        render: () => (
          <div className="flex min-w-0 flex-col gap-2">
            <p className="m-0 text-body text-fg">
              Platform chrome options in <code className="font-mono text-code-small text-fg">window.ts</code> configure{" "}
              <code className="font-mono text-code-small text-fg">hiddenInset</code> on macOS and frameless CSD on Linux:
            </p>
            <CodeBlock language="ts" code={snippet} />
          </div>
        ),
      },
    ],
    [snippet],
  );

  return (
    <VirtualList
      ariaLabel="Session transcript"
      items={entries}
      getItemKey={(entry) => entry.id}
      estimateSize={() => 84}
      layout="centered"
      followBottom
      renderItem={(entry) => entry.render()}
    />
  );
}

function SessionComposerFooter({ pane }: SlotProps) {
  const [prompt, setPrompt] = useState("");
  return (
    <PromptComposer
      value={prompt}
      onValueChange={setPrompt}
      placeholder={`Message ${pane.title}, / for commands`}
      attachments={[{ id: "att-1", label: "SlotGrid.tsx" }]}
      onSubmit={() => setPrompt("")}
    />
  );
}

export function SessionSlot({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  return (
    <SlotContainer chrome={chrome} layout="centered" scroll="virtual" footer={<SessionComposerFooter pane={pane} />}>
      <SessionTranscriptList snippet={TRANSCRIPT_SNIPPET} />
    </SlotContainer>
  );
}
