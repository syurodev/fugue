import {
  Bubble,
  BubbleContent,
  Message,
  MessageContent,
  MessageHeader,
  TraceCollapsible,
  TraceCollapsibleContent,
  TraceCollapsibleTrigger,
  TraceDescription,
  TraceLine,
  TraceTitle,
} from "../../../../../kit";
import { displayView, type TranscriptItemVM } from "../../../../data";
import { MarkdownView, MentionedText } from "../../../../markdown";
import { QuotaHeavyChip } from "../../QuotaHeavyChip";
import { useOpenState } from "../../viewStore";
import { formatDuration } from "../rowSpec";
import { useLiveTokens, useOptionalSessionContext } from "../SessionContext";
import { ClampedBlock } from "./ClampedBlock";
import { MessageActions } from "./MessageActions";
import { useFullText } from "./OutputBlock";

const ORIGIN_LABEL: Readonly<Record<string, string>> = { lead: "From lead", fugue: "Fugue" };

/** The user's message: a soft pill on the right (Message and Bubble lay it out; the text is plain). `clamp` cuts a long one with Show more. */
export function UserRow({ item, clamp = false }: { readonly item: TranscriptItemVM; readonly clamp?: boolean }) {
  const label = ORIGIN_LABEL[item.metadata.origin || item.turnOrigin];
  const text = displayView(item).text;
  const vendor = useOptionalSessionContext()?.vendor;
  return (
    <Message align="end" data-part="user-message">
      <MessageContent>
        {label ? <MessageHeader className="justify-end">{label}</MessageHeader> : null}
        <Bubble variant="secondary" align="end">
          <BubbleContent className="whitespace-pre-wrap text-prose text-fg">
            {clamp ? (
              <ClampedBlock id={item.id}>
                <MentionedText text={text} />
              </ClampedBlock>
            ) : (
              <MentionedText text={text} />
            )}
          </BubbleContent>
        </Bubble>
        <QuotaHeavyChip vendor={vendor} text={text} className="self-end" />
        <MessageActions text={text} createdAt={item.createdAt} align="end" />
      </MessageContent>
    </Message>
  );
}

/** The assistant's message: a ghost bubble, so no bubble, avatar or border; our markdown draws the page. */
export function AssistantRow({ item, footer }: { readonly item: TranscriptItemVM; readonly footer?: string }) {
  const streaming = item.streaming !== undefined;
  const full = useFullText(item);
  const text = full.text ?? displayView(item).text;
  const session = useOptionalSessionContext();
  const scope = session ? { workspaceId: session.workspaceId, rootName: session.rootName } : undefined;
  return (
    <Message data-part="assistant-message" aria-busy={streaming || undefined}>
      <MessageContent>
        <Bubble variant="ghost">
          <BubbleContent>
            <MarkdownView text={text} trust="trusted" streaming={streaming} localImageScope={scope} />
          </BubbleContent>
        </Bubble>
        {full.offer}
        {streaming ? null : <MessageActions text={text} createdAt={item.createdAt} footer={footer} />}
      </MessageContent>
    </Message>
  );
}

/** A quiet line (Chain of Thought recipe): "Thought for 6s", opening to what the vendor lets us see. Streaming reasoning is open. */
export function ReasoningRow({ item }: { readonly item: TranscriptItemVM }) {
  const streaming = item.streaming !== undefined;
  const text = displayView(item).text;
  const [open, setOpen] = useOpenState(`reasoning:${item.id}`, streaming);
  const tokens = useLiveTokens(item.id);
  const redacted = item.metadata.reasoningState === "redacted";
  const label = streaming ? "Thinking…" : item.metadata.durationMillis > 0 ? `Thought for ${formatDuration(item.metadata.durationMillis)}` : "Thought";
  const openable = text !== "" && !redacted;
  const line = (
    <TraceLine status={streaming ? "running" : undefined}>
      <TraceTitle className="text-small">{redacted ? `${label} (hidden by the vendor)` : label}</TraceTitle>
      {tokens ? <TraceDescription className="text-small">{tokens}</TraceDescription> : null}
    </TraceLine>
  );
  if (!openable) return <div data-part="reasoning">{line}</div>;
  return (
    <TraceCollapsible data-part="reasoning" open={open} onOpenChange={setOpen}>
      <TraceCollapsibleTrigger>{line}</TraceCollapsibleTrigger>
      <TraceCollapsibleContent>
        <p className="m-0 whitespace-pre-wrap text-small">{text}</p>
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}
