import { describe, expect, it } from "vitest";
import { CLAIM_MEMORY, CLAIM_TTL_MS, createAgentUiFocus } from "./agentUiFocus";

function setup() {
  let t = 1_000;
  const focus = createAgentUiFocus(() => t);
  return {
    focus,
    advance: (ms: number) => {
      t += ms;
    },
  };
}

describe("agent ui window claim (UIA-17, UIA-E12)", () => {
  it("lets only the most recently focused window handle a request: two windows, one handler", () => {
    const { focus } = setup();
    focus.opened(1);
    focus.opened(2);
    // Window 2 is the newest. Window 1 asks first and is refused; window 2 takes it.
    expect(focus.claim(1, "r1")).toBe(false);
    expect(focus.claim(2, "r1")).toBe(true);
    focus.focused(1);
    expect(focus.claim(2, "r2")).toBe(false);
    expect(focus.claim(1, "r2")).toBe(true);
  });

  it("grants a request id once, even to the same window", () => {
    const { focus } = setup();
    focus.opened(1);
    expect(focus.claim(1, "r1")).toBe(true);
    expect(focus.claim(1, "r1")).toBe(false);
  });

  it("forgets a window that closed, so the next one on the list handles requests", () => {
    const { focus } = setup();
    focus.opened(1);
    focus.opened(2);
    focus.closed(2);
    expect(focus.claim(1, "r1")).toBe(true);
    focus.closed(1);
    expect(focus.claim(1, "r2")).toBe(false);
  });

  it("refuses an id that is empty or over 128 bytes, and a window it does not know", () => {
    const { focus } = setup();
    focus.opened(1);
    expect(focus.claim(1, "")).toBe(false);
    expect(focus.claim(1, "x".repeat(129))).toBe(false);
    expect(focus.claim(9, "r1")).toBe(false);
  });

  it("remembers a claimed id for 30 s on the injected clock, then lets it go", () => {
    const { focus, advance } = setup();
    focus.opened(1);
    expect(focus.claim(1, "r1")).toBe(true);
    advance(CLAIM_TTL_MS - 1);
    expect(focus.claim(1, "r1")).toBe(false);
    advance(1);
    expect(focus.claim(1, "r1")).toBe(true);
  });

  it("keeps a bounded memory", () => {
    const { focus } = setup();
    focus.opened(1);
    for (let i = 0; i < CLAIM_MEMORY + 10; i++) expect(focus.claim(1, `r${i}`)).toBe(true);
    // The oldest ids were pushed out to stay within the cap.
    expect(focus.claim(1, "r0")).toBe(true);
    expect(focus.claim(1, `r${CLAIM_MEMORY + 9}`)).toBe(false);
  });
});
