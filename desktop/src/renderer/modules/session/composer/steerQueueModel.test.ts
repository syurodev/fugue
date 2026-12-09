import { describe, expect, it } from "vitest";
import {
  canEnqueue,
  enqueuePrompt,
  MAX_QUEUED_PROMPTS,
  popNextQueued,
  type QueuedPrompt,
  queuedPreviewLabel,
  removeQueuedPrompt,
  streamingSubmitMode,
} from "./steerQueueModel";

const item = (id: string, text: string, attachments = 0): QueuedPrompt => ({
  id,
  text,
  attachments: Array.from({ length: attachments }, (_, idx) => ({
    id: `${id}-a${idx}`,
    name: `file-${idx}.txt`,
    mediaType: "text/plain",
    size: 10,
    data: new Uint8Array([1]),
  })),
});

describe("steerQueueModel", () => {
  it("selects send, steer, or queue mode based on streaming and capability", () => {
    expect(streamingSubmitMode(false, false)).toBe("send");
    expect(streamingSubmitMode(false, true)).toBe("send");
    expect(streamingSubmitMode(true, true)).toBe("steer");
    expect(streamingSubmitMode(true, false)).toBe("queue");
  });

  it("enforces MAX_QUEUED_PROMPTS and preserves FIFO order", () => {
    let queue: readonly QueuedPrompt[] = [];
    for (let i = 0; i < MAX_QUEUED_PROMPTS; i++) {
      expect(canEnqueue(queue)).toBeNull();
      queue = enqueuePrompt(queue, item(`q${i}`, `msg ${i}`));
    }
    expect(canEnqueue(queue)).toContain(`${MAX_QUEUED_PROMPTS}`);

    const popped = popNextQueued(queue);
    expect(popped.next?.id).toBe("q0");
    expect(popped.rest).toHaveLength(MAX_QUEUED_PROMPTS - 1);

    const removed = removeQueuedPrompt(popped.rest, "q5");
    expect(removed.some((q) => q.id === "q5")).toBe(false);
    expect(removed).toHaveLength(MAX_QUEUED_PROMPTS - 2);
  });

  it("formats single-line preview labels and attachment-only fallback", () => {
    expect(queuedPreviewLabel(item("1", "  line one\n\tline   two  "))).toBe("line one line two");
    expect(queuedPreviewLabel(item("2", "   ", 1))).toBe("[1 attachment]");
    expect(queuedPreviewLabel(item("3", "", 3))).toBe("[3 attachments]");
  });
});
