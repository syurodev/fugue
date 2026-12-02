import { describe, expect, it } from "vitest";
import { NO_HISTORY, stepHistory } from "./promptHistory";

const PROMPTS = ["first", "second", "third"];

describe("prompt history", () => {
  it("recalls the newest prompt on ↑ in an empty box, then walks back; ↓ walks forward and past the newest empties the box", () => {
    let step = stepHistory(PROMPTS, NO_HISTORY, "ArrowUp", "", false);
    expect(step.text).toBe("third");
    step = stepHistory(PROMPTS, step.state, "ArrowUp", "third", false);
    expect(step.text).toBe("second");
    step = stepHistory(PROMPTS, step.state, "ArrowDown", "second", false);
    expect(step.text).toBe("third");
    step = stepHistory(PROMPTS, step.state, "ArrowDown", "third", false);
    expect(step.text).toBe("");
    expect(step.state).toEqual(NO_HISTORY);
  });

  it("leaves the key alone when the box holds typed text, so a suggestion list or an IME composition keeps it", () => {
    expect(stepHistory(PROMPTS, NO_HISTORY, "ArrowUp", "typed", false).text).toBeUndefined();
    expect(stepHistory(PROMPTS, NO_HISTORY, "ArrowUp", "", true).text).toBeUndefined();
    const recalled = stepHistory(PROMPTS, NO_HISTORY, "ArrowUp", "", false);
    expect(stepHistory(PROMPTS, recalled.state, "ArrowUp", "third edited", false).text).toBeUndefined();
  });

  it("does nothing without prompts, and ↓ with nothing recalled is not ours", () => {
    expect(stepHistory([], NO_HISTORY, "ArrowUp", "", false).text).toBeUndefined();
    expect(stepHistory(PROMPTS, NO_HISTORY, "ArrowDown", "", false).text).toBeUndefined();
  });
});
