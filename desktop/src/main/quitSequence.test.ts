import { describe, expect, it } from "vitest";
import { QuitSequence } from "./quitSequence";

describe("QuitSequence", () => {
  it("starts idle, remembers a quit and forgets it on cancel", () => {
    const quit = new QuitSequence();
    expect(quit.isQuitting()).toBe(false);
    quit.begin();
    expect(quit.isQuitting()).toBe(true);
    quit.cancel();
    expect(quit.isQuitting()).toBe(false);
  });

  it("treats a repeated begin (a second Cmd+Q) like the first", () => {
    const quit = new QuitSequence();
    quit.begin();
    quit.begin();
    expect(quit.isQuitting()).toBe(true);
    quit.cancel();
    expect(quit.isQuitting()).toBe(false);
  });

  it.each(["darwin", "linux", "win32"] as const)("finishes a quit in progress on %s, even in background mode", (platform) => {
    const quit = new QuitSequence();
    quit.begin();
    expect(quit.onAllWindowsClosed(platform, false)).toBe("quit");
    expect(quit.onAllWindowsClosed(platform, true)).toBe("quit");
  });

  it("keeps the app after the last window closes on macOS when no quit was asked for", () => {
    const quit = new QuitSequence();
    expect(quit.onAllWindowsClosed("darwin", false)).toBe("keep");
    expect(quit.onAllWindowsClosed("darwin", true)).toBe("keep");
  });

  it("quits after the last window closes on other platforms, unless background mode is active", () => {
    const quit = new QuitSequence();
    expect(quit.onAllWindowsClosed("linux", false)).toBe("quit");
    expect(quit.onAllWindowsClosed("win32", false)).toBe("quit");
    expect(quit.onAllWindowsClosed("linux", true)).toBe("keep");
  });

  it("is an ordinary close again once a cancelled quit is forgotten", () => {
    const quit = new QuitSequence();
    quit.begin();
    quit.cancel();
    expect(quit.onAllWindowsClosed("darwin", false)).toBe("keep");
  });
});
