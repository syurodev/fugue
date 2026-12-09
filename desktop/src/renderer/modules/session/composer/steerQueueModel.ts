import type { DraftAttachment } from "./attachmentModel";

export const MAX_QUEUED_PROMPTS = 10;

export interface QueuedPrompt {
  readonly id: string;
  readonly text: string;
  readonly attachments: readonly DraftAttachment[];
}

export type StreamingSubmitMode = "send" | "steer" | "queue";

export function streamingSubmitMode(streaming: boolean, canSteer: boolean): StreamingSubmitMode {
  if (!streaming) return "send";
  return canSteer ? "steer" : "queue";
}

export function canEnqueue(queue: readonly QueuedPrompt[]): string | null {
  if (queue.length >= MAX_QUEUED_PROMPTS) {
    return `You can queue at most ${MAX_QUEUED_PROMPTS} messages while a turn is running.`;
  }
  return null;
}

export function enqueuePrompt(queue: readonly QueuedPrompt[], item: QueuedPrompt): readonly QueuedPrompt[] {
  return [...queue, item];
}

export function removeQueuedPrompt(queue: readonly QueuedPrompt[], id: string): readonly QueuedPrompt[] {
  return queue.filter((item) => item.id !== id);
}

export function popNextQueued(queue: readonly QueuedPrompt[]): { readonly next: QueuedPrompt | undefined; readonly rest: readonly QueuedPrompt[] } {
  if (queue.length === 0) return { next: undefined, rest: queue };
  const [next, ...rest] = queue;
  return { next, rest };
}

export function queuedPreviewLabel(item: Pick<QueuedPrompt, "text" | "attachments">): string {
  const collapsed = item.text.replace(/\s+/g, " ").trim();
  if (collapsed !== "") return collapsed;
  const count = item.attachments.length;
  return count === 1 ? "[1 attachment]" : `[${count} attachments]`;
}
