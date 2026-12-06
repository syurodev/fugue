import { describe, expect, it } from "vitest";
import { canRestartTask, canStopTask, isSuperseded } from "./teamControlsModel";
import type { TaskNodeVM } from "./teamTypes";

const nodeWithState = (state: string): Pick<TaskNodeVM, "state"> => ({ state });

const taskWithIds = (taskId: string, retryOf = ""): Pick<TaskNodeVM, "taskId" | "retryOf"> => ({ taskId, retryOf });

describe("canStopTask", () => {
  it("shows Stop on the active states and nowhere else", () => {
    for (const state of ["starting", "running", "asking", "checking"]) {
      expect(canStopTask(nodeWithState(state)), state).toBe(true);
    }
    for (const state of ["queued", "review", "integrating", "done", "failed", "stopped", "cancelled", "unknown"]) {
      expect(canStopTask(nodeWithState(state)), state).toBe(false);
    }
  });
});

describe("canRestartTask", () => {
  it("shows Restart on stopped and failed tasks only", () => {
    for (const state of ["stopped", "failed"]) {
      expect(canRestartTask(nodeWithState(state)), state).toBe(true);
    }
    for (const state of ["queued", "starting", "running", "asking", "checking", "review", "integrating", "done", "cancelled", "unknown"]) {
      expect(canRestartTask(nodeWithState(state)), state).toBe(false);
    }
  });

  it("never shows both controls for one state", () => {
    for (const state of ["queued", "starting", "running", "asking", "checking", "review", "integrating", "done", "failed", "stopped", "cancelled", "unknown"]) {
      const node = nodeWithState(state);
      expect(canStopTask(node) && canRestartTask(node), state).toBe(false);
    }
  });
});

describe("isSuperseded", () => {
  it("reports a task another attempt was restarted from", () => {
    const tasks = [taskWithIds("t1.api"), taskWithIds("t1.api.r1", "t1.api")];
    expect(isSuperseded(taskWithIds("t1.api"), tasks)).toBe(true);
    expect(isSuperseded(taskWithIds("t1.api.r1"), tasks)).toBe(false);
    expect(isSuperseded(taskWithIds("t1.docs"), tasks)).toBe(false);
    expect(isSuperseded(taskWithIds("t1.docs"), [])).toBe(false);
  });
});
