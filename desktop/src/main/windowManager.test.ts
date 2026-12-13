import type { MessagePortMain } from "electron";
import { describe, expect, it, vi } from "vitest";
import { AGENT_UI_CLAIM_CHANNEL } from "../shared/agentUi";
import { WINDOW_CONTROL_CHANNELS } from "../shared/windowControls";
import { CloseGuard } from "./closeGuard";
import { PortBroker } from "./portBroker";
import { QuitSequence } from "./quitSequence";
import { windowBrowserOptions } from "./windowConfig";
import { type IpcInvokeEventLike, type IpcMainHandleLike, type IpcMainOnLike, type ManagedWindow, type WebContentsLike, WindowManager } from "./windowManager";

describe("windowBrowserOptions (DA-10)", () => {
  it("uses hiddenInset with trafficLightPosition on macOS", () => {
    const opts = windowBrowserOptions("/app/out", "darwin");
    expect(opts.titleBarStyle).toBe("hiddenInset");
    expect(opts.trafficLightPosition).toEqual({ x: 14, y: 10 });
    expect(opts.frame).toBeUndefined();
    expect(opts.show).toBe(false);
    expect(opts.webPreferences?.sandbox).toBe(true);
    expect(opts.webPreferences?.contextIsolation).toBe(true);
    expect(opts.webPreferences?.nodeIntegration).toBe(false);
  });

  it("uses frameless window (frame: false) on Linux and other platforms", () => {
    for (const platform of ["linux", "win32"] as const) {
      const opts = windowBrowserOptions("/app/out", platform);
      expect(opts.frame).toBe(false);
      expect(opts.titleBarStyle).toBeUndefined();
      expect(opts.webPreferences?.sandbox).toBe(true);
      expect(opts.webPreferences?.nodeIntegration).toBe(false);
    }
  });

  it("applies optional position overrides for cascaded secondary windows", () => {
    const opts = windowBrowserOptions("/app/out", "linux", { x: 140, y: 88, width: 1100, height: 760 });
    expect(opts.x).toBe(140);
    expect(opts.y).toBe(88);
    expect(opts.width).toBe(1100);
    expect(opts.height).toBe(760);
  });
});

interface FakeWindow extends ManagedWindow {
  emit(event: "maximize" | "unmaximize" | "focus" | "closed"): void;
  emitClose(): { prevented: boolean };
  /** `close()` that reports whether the window really went (nothing prevented it), as Electron's quit needs. */
  closeAndReport(): boolean;
  /** A webContents event: a crash, a hang, a navigation. */
  emitContents(event: string, ...args: unknown[]): void;
  readonly sentMessages: Array<{ channel: string; args: unknown[] }>;
}

function createFakeWindow(id: number, bounds = { x: 100, y: 60, width: 1280, height: 820 }): FakeWindow {
  let destroyed = false;
  let maximized = false;
  const sentMessages: Array<{ channel: string; args: unknown[] }> = [];
  const listeners = new Map<string, Array<(...args: unknown[]) => void>>();
  const contentsListeners = new Map<string, Array<(...args: unknown[]) => void>>();
  const mainFrame = { url: "app://app/" };

  const webContents: WebContentsLike = {
    mainFrame,
    isDestroyed: () => destroyed,
    send: (channel: string, ...args: unknown[]) => {
      sentMessages.push({ channel, args });
    },
    on: (event: string, listener: (...args: never[]) => void) => {
      const existing = contentsListeners.get(event) ?? [];
      existing.push(listener as (...args: unknown[]) => void);
      contentsListeners.set(event, existing);
    },
  };

  const addListener = (event: string, listener: (...args: never[]) => void) => {
    const existing = listeners.get(event) ?? [];
    existing.push(listener as (...args: unknown[]) => void);
    listeners.set(event, existing);
  };

  const emit = (event: string, ...args: unknown[]) => {
    for (const fn of listeners.get(event) ?? []) {
      fn(...args);
    }
  };

  return {
    id,
    webContents,
    sentMessages,
    isDestroyed: () => destroyed,
    isMaximized: () => maximized,
    minimize: vi.fn(),
    maximize: () => {
      maximized = true;
      emit("maximize");
    },
    unmaximize: () => {
      maximized = false;
      emit("unmaximize");
    },
    close: () => {
      closeAndReport();
    },
    closeAndReport,
    getBounds: () => bounds,
    on: (event: string, listener: (...args: never[]) => void) => addListener(event, listener),
    emit: (event) => emit(event),
    emitClose,
    emitContents: (event, ...args) => {
      for (const fn of contentsListeners.get(event) ?? []) fn(...args);
    },
  };

  function closeAndReport(): boolean {
    const { prevented } = emitClose();
    if (!prevented) {
      destroyed = true;
      emit("closed");
    }
    return !prevented;
  }

  function emitClose() {
    let prevented = false;
    emit("close", {
      preventDefault: () => {
        prevented = true;
      },
    });
    return { prevented };
  }
}

interface HarnessOptions {
  queryActiveWork?: () => Promise<{ activeSessions: number; activeTeams: number }>;
  confirmClose?: () => Promise<boolean>;
}

function createHarness(options: HarnessOptions = {}) {
  const quit = new QuitSequence();
  let nextId = 1;
  const createdWindows: FakeWindow[] = [];
  const createdOptions: Array<unknown> = [];
  const detachedIds: number[] = [];
  const onAllClosed = vi.fn();

  const broker = new PortBroker({
    hostlink: () => ({ postMessage: () => undefined }),
    runningHostlink: () => ({
      postMessage: (msg: unknown) => {
        const m = msg as { t?: string; windowId?: number };
        if (m.t === "detach" && typeof m.windowId === "number") detachedIds.push(m.windowId);
      },
    }),
    newChannel: () => ({
      port1: {} as MessagePortMain,
      port2: {} as MessagePortMain,
    }),
  });

  const handlers = new Map<string, (event: IpcInvokeEventLike, ...args: unknown[]) => unknown>();
  const sendHandlers = new Map<string, (event: IpcInvokeEventLike, ...args: unknown[]) => void>();
  const ipc: IpcMainHandleLike & IpcMainOnLike = {
    handle: (channel, listener) => {
      handlers.set(channel, listener);
    },
    on: (channel, listener) => {
      sendHandlers.set(channel, listener);
    },
  };

  const manager = new WindowManager({
    createWindow: (options) => {
      createdOptions.push(options);
      const win = createFakeWindow(nextId++, options?.x !== undefined ? { x: options.x, y: options.y ?? 60, width: 1280, height: 820 } : undefined);
      createdWindows.push(win);
      return win;
    },
    fromWebContents: (contents) => createdWindows.find((w) => w.webContents === contents) ?? null,
    closeGuard: new CloseGuard(),
    quit,
    broker,
    queryActiveWork: options.queryActiveWork ?? (async () => ({ activeSessions: 0, activeTeams: 0 })),
    confirmClose: options.confirmClose ?? (async () => true),
    onAllWindowsClosed: onAllClosed,
  });

  manager.wireIpc(ipc);

  return { manager, handlers, sendHandlers, createdWindows, createdOptions, detachedIds, onAllClosed, quit };
}

describe("WindowManager", () => {
  it("validates IPC sender frame and rejects untrusted senders", async () => {
    const { manager, handlers, createdWindows } = createHarness();
    const win = manager.openWindow();
    const fakeWin = createdWindows[0];
    expect(fakeWin).toBeDefined();
    const toggle = handlers.get(WINDOW_CONTROL_CHANNELS.toggleMaximize);
    expect(toggle).toBeDefined();

    // Missing sender
    expect(await toggle?.({})).toBe(false);
    // Untrusted subframe
    expect(await toggle?.({ sender: win.webContents, senderFrame: { url: "app://app/" } })).toBe(false);
    // Untrusted external URL even when matching frame object
    const evilFrame = { url: "https://evil.example/" };
    expect(
      await toggle?.({
        sender: { mainFrame: evilFrame, isDestroyed: () => false, send: () => undefined, on: () => undefined },
        senderFrame: evilFrame,
      }),
    ).toBe(false);

    // Valid trusted main frame
    const trustedEvent: IpcInvokeEventLike = { sender: win.webContents, senderFrame: win.webContents.mainFrame };
    expect(await toggle?.(trustedEvent)).toBe(true);
    expect(win.isMaximized()).toBe(true);
    expect(fakeWin?.sentMessages).toEqual([{ channel: WINDOW_CONTROL_CHANNELS.maximizedChanged, args: [true] }]);

    expect(await toggle?.(trustedEvent)).toBe(false);
    expect(win.isMaximized()).toBe(false);
    expect(fakeWin?.sentMessages).toHaveLength(2);
  });

  it("supports minimize, isMaximized, and newWindow with cascaded bounds and cleanup", async () => {
    const { manager, handlers, createdOptions, detachedIds, onAllClosed } = createHarness();
    const first = manager.openWindow();
    const trustedFirst: IpcInvokeEventLike = { sender: first.webContents, senderFrame: first.webContents.mainFrame };

    await handlers.get(WINDOW_CONTROL_CHANNELS.minimize)?.(trustedFirst);
    expect(first.minimize).toHaveBeenCalledTimes(1);

    const secondId = await handlers.get(WINDOW_CONTROL_CHANNELS.newWindow)?.(trustedFirst);
    expect(secondId).toBe(2);
    expect(manager.windowCount()).toBe(2);
    expect(createdOptions[1]).toEqual({ x: 128, y: 88 });

    const second = manager.getWindow(2);
    expect(second).toBeDefined();
    const trustedSecond: IpcInvokeEventLike = { sender: second?.webContents, senderFrame: second?.webContents.mainFrame };
    expect(await handlers.get(WINDOW_CONTROL_CHANNELS.isMaximized)?.(trustedSecond)).toBe(false);

    // Closing secondary window releases its PortBroker id immediately without dropping app lease.
    await handlers.get(WINDOW_CONTROL_CHANNELS.close)?.(trustedSecond);
    expect(manager.windowCount()).toBe(1);
    expect(detachedIds).toEqual([2]);
    expect(onAllClosed).not.toHaveBeenCalled();

    // Closing final window goes through CloseGuard (idle -> closes) and notifies onAllWindowsClosed.
    await handlers.get(WINDOW_CONTROL_CHANNELS.close)?.(trustedFirst);
    await vi.waitFor(() => {
      expect(manager.windowCount()).toBe(0);
    });
    expect(detachedIds).toEqual([2, 1]);
    expect(onAllClosed).toHaveBeenCalledTimes(1);
  });
});

describe("WindowManager unsaved-changes gate (FE-07)", () => {
  function setup() {
    const harness = createHarness();
    const win = harness.manager.openWindow();
    const fake = harness.createdWindows[0] as FakeWindow;
    const event: IpcInvokeEventLike = { sender: win.webContents, senderFrame: win.webContents.mainFrame };
    const setCount = (count: unknown, ev: IpcInvokeEventLike = event) => harness.sendHandlers.get(WINDOW_CONTROL_CHANNELS.setUnsavedCount)?.(ev, count);
    const resolve = (proceed: boolean) => harness.sendHandlers.get(WINDOW_CONTROL_CHANNELS.resolveClose)?.(event, proceed);
    const requests = () => fake.sentMessages.filter((m) => m.channel === WINDOW_CONTROL_CHANNELS.closeRequested);
    // With count 0 the close reaches the existing CloseGuard, which closes an idle last window asynchronously.
    const expectClosesThroughGuard = async () => {
      fake.emitClose();
      await vi.waitFor(() => expect(harness.manager.windowCount()).toBe(0));
    };
    return { ...harness, win, fake, setCount, resolve, requests, expectClosesThroughGuard };
  }

  it("passes a close through to CloseGuard when the count is 0", async () => {
    const { requests, expectClosesThroughGuard } = setup();
    await expectClosesThroughGuard();
    expect(requests()).toHaveLength(0);
  });

  it("prevents a close with unsaved buffers and asks the renderer", () => {
    const { manager, fake, setCount, requests } = setup();
    setCount(2);
    expect(fake.emitClose().prevented).toBe(true);
    expect(requests()).toHaveLength(1);
    expect(requests()[0]?.args).toEqual([]);
    expect(manager.windowCount()).toBe(1);
  });

  it("asks again on a second close or quit while a request is outstanding, and the answer still closes the window", async () => {
    const { manager, fake, setCount, resolve, requests } = setup();
    setCount(2);
    fake.emitClose();
    expect(fake.emitClose().prevented).toBe(true);
    expect(requests()).toHaveLength(2);
    resolve(true);
    await vi.waitFor(() => expect(manager.windowCount()).toBe(0));
  });

  it.each([
    ["the renderer process is gone", "render-process-gone", []],
    ["the renderer is unresponsive", "unresponsive", []],
    ["the page reloads or navigates", "did-start-navigation", [{ isMainFrame: true, isSameDocument: false }]],
  ])("forgets the count and the question when %s, so the window can close", async (_, event, args) => {
    const { fake, setCount, requests, resolve, expectClosesThroughGuard } = setup();
    setCount(3);
    fake.emitClose();
    expect(requests()).toHaveLength(1);
    fake.emitContents(event, ...args);
    resolve(true);
    await expectClosesThroughGuard();
    expect(requests()).toHaveLength(1);
  });

  it("keeps the count across a subframe navigation and a same-document navigation", () => {
    const { fake, setCount, requests } = setup();
    setCount(3);
    fake.emitContents("did-start-navigation", { isMainFrame: false, isSameDocument: false });
    fake.emitContents("did-start-navigation", { isMainFrame: true, isSameDocument: true });
    expect(fake.emitClose().prevented).toBe(true);
    expect(requests()).toHaveLength(1);
  });

  it("resolveClose(true) lets the next close through exactly once", async () => {
    const { manager, fake, setCount, resolve, requests } = setup();
    setCount(1);
    fake.emitClose();
    resolve(true);
    await vi.waitFor(() => expect(manager.windowCount()).toBe(0));
    expect(requests()).toHaveLength(1);
  });

  it("resolveClose(false) keeps the window and allows a later request", () => {
    const { manager, fake, setCount, resolve, requests } = setup();
    setCount(1);
    fake.emitClose();
    resolve(false);
    expect(manager.windowCount()).toBe(1);
    expect(fake.emitClose().prevented).toBe(true);
    expect(requests()).toHaveLength(2);
  });

  it("ignores resolveClose(true) with no outstanding request", () => {
    const { manager, fake, setCount, resolve, requests } = setup();
    setCount(1);
    resolve(true);
    expect(manager.windowCount()).toBe(1);
    fake.emitClose();
    expect(requests()).toHaveLength(1);
  });

  it("ignores invalid counts", async () => {
    const { setCount, requests, expectClosesThroughGuard } = setup();
    for (const bad of [-1, 1.5, Number.NaN, Number.POSITIVE_INFINITY, 10_001, "3", null, undefined, {}]) setCount(bad);
    await expectClosesThroughGuard();
    expect(requests()).toHaveLength(0);
  });

  it("ignores counts from untrusted senders", async () => {
    const { win, setCount, requests, expectClosesThroughGuard } = setup();
    setCount(3, { sender: win.webContents, senderFrame: { url: "app://app/" } });
    setCount(3, {});
    await expectClosesThroughGuard();
    expect(requests()).toHaveLength(0);
  });

  it("accepts the maximum count and lets a later 0 clear it", async () => {
    const { fake, setCount, requests, expectClosesThroughGuard } = setup();
    setCount(10_000);
    fake.emitClose();
    expect(requests()).toHaveLength(1);
    setCount(0);
    await expectClosesThroughGuard();
    expect(requests()).toHaveLength(1);
  });
});

/**
 * Electron's quit, as observed on a real build: `app.quit()` emits `before-quit` and asks every window to close; a prevented `close`
 * cancels the quit for good (a later close of that window emits `window-all-closed` instead). Wired like index.ts.
 */
function createFakeApp(harness: ReturnType<typeof createHarness>, platform: NodeJS.Platform, backgroundActive = false) {
  const state = { exited: false, quitCalls: 0, beforeQuit: 0, electronQuitting: false };
  const app = {
    state,
    quit: () => {
      state.quitCalls++;
      if (state.exited || state.electronQuitting) return;
      state.beforeQuit++;
      harness.quit.begin();
      if (harness.createdWindows.every((w) => w.isDestroyed())) {
        state.exited = true;
        return;
      }
      state.electronQuitting = true;
      for (const win of harness.createdWindows.filter((w) => !w.isDestroyed())) {
        if (!win.closeAndReport()) state.electronQuitting = false;
      }
    },
    /** What the window "closed" listener plus Electron do once a window is gone. */
    afterClose: () => {
      if (harness.createdWindows.some((w) => !w.isDestroyed())) return;
      if (state.electronQuitting) {
        state.exited = true;
        return;
      }
      if (harness.quit.onAllWindowsClosed(platform, backgroundActive) === "quit") app.quit();
    },
  };
  return app;
}

describe("WindowManager quit sequence", () => {
  const work = { activeSessions: 2, activeTeams: 0 };
  const idle = { activeSessions: 0, activeTeams: 0 };

  function setupQuit(platform: NodeJS.Platform, options: HarnessOptions = {}, backgroundActive = false) {
    const harness = createHarness(options);
    const win = harness.manager.openWindow();
    const fake = harness.createdWindows[0] as FakeWindow;
    const app = createFakeApp(harness, platform, backgroundActive);
    // Electron calls window-all-closed after the last "closed".
    harness.onAllClosed.mockImplementation(() => app.afterClose());
    const event: IpcInvokeEventLike = { sender: win.webContents, senderFrame: win.webContents.mainFrame };
    const setCount = (count: number) => harness.sendHandlers.get(WINDOW_CONTROL_CHANNELS.setUnsavedCount)?.(event, count);
    const resolve = (proceed: boolean) => harness.sendHandlers.get(WINDOW_CONTROL_CHANNELS.resolveClose)?.(event, proceed);
    return { ...harness, fake, app, setCount, resolve };
  }

  it.each(["darwin", "linux"] as const)("quits the whole app on %s when nothing is running and nothing is unsaved", async (platform) => {
    const { app, manager } = setupQuit(platform, { queryActiveWork: async () => idle });
    app.quit();
    await vi.waitFor(() => expect(app.state.exited).toBe(true));
    expect(manager.windowCount()).toBe(0);
  });

  it("asks about running work on quit, and Close anyway quits the whole app", async () => {
    let release: (v: boolean) => void = () => undefined;
    const confirmClose = vi.fn(() => new Promise<boolean>((resolve) => (release = resolve)));
    const { app, manager, quit } = setupQuit("darwin", { queryActiveWork: async () => work, confirmClose });
    app.quit();
    await vi.waitFor(() => expect(confirmClose).toHaveBeenCalledTimes(1));
    expect(app.state.exited).toBe(false);
    expect(manager.windowCount()).toBe(1);
    expect(quit.isQuitting()).toBe(true);
    release(true);
    await vi.waitFor(() => expect(app.state.exited).toBe(true));
  });

  it("keeps everything open on Cancel and lets a later red-button close keep the app on macOS", async () => {
    let answer = false;
    const confirmClose = vi.fn(async () => answer);
    const { app, fake, manager, quit } = setupQuit("darwin", { queryActiveWork: async () => work, confirmClose });
    app.quit();
    await vi.waitFor(() => expect(quit.isQuitting()).toBe(true));
    await vi.waitFor(() => expect(confirmClose).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(quit.isQuitting()).toBe(false));
    expect(manager.windowCount()).toBe(1);
    expect(app.state.exited).toBe(false);

    // Red button, with no work left to ask about: the window goes, the app stays in the Dock.
    answer = true;
    fake.close();
    await vi.waitFor(() => expect(confirmClose).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(manager.windowCount()).toBe(0));
    expect(app.state.exited).toBe(false);
    expect(quit.isQuitting()).toBe(false);
  });

  it("does not stack dialogs or lose the quit when a second quit arrives while the dialog is open", async () => {
    let release: (v: boolean) => void = () => undefined;
    const confirmClose = vi.fn(() => new Promise<boolean>((resolve) => (release = resolve)));
    const { app, quit } = setupQuit("darwin", { queryActiveWork: async () => work, confirmClose });
    app.quit();
    await vi.waitFor(() => expect(confirmClose).toHaveBeenCalledTimes(1));
    // Electron reset its own quit when the close was prevented, so the second Cmd+Q runs the whole sequence again.
    app.quit();
    app.quit();
    expect(app.state.beforeQuit).toBe(3);
    expect(confirmClose).toHaveBeenCalledTimes(1);
    expect(quit.isQuitting()).toBe(true);
    release(true);
    await vi.waitFor(() => expect(app.state.exited).toBe(true));
  });

  it("asks the unsaved gate first on quit: Discard continues the quit", async () => {
    const { app, fake, setCount, resolve } = setupQuit("darwin", { queryActiveWork: async () => idle });
    setCount(2);
    app.quit();
    const asked = () => fake.sentMessages.filter((m) => m.channel === WINDOW_CONTROL_CHANNELS.closeRequested);
    expect(asked()).toHaveLength(1);
    expect(app.state.exited).toBe(false);
    resolve(true);
    await vi.waitFor(() => expect(app.state.exited).toBe(true));
  });

  it("asks the unsaved gate first on quit: Cancel cancels the quit and a later close is an ordinary one", async () => {
    const { app, fake, manager, setCount, resolve, quit } = setupQuit("darwin", { queryActiveWork: async () => idle });
    setCount(2);
    app.quit();
    expect(quit.isQuitting()).toBe(true);
    resolve(false);
    expect(quit.isQuitting()).toBe(false);
    expect(manager.windowCount()).toBe(1);
    expect(app.state.exited).toBe(false);

    setCount(0);
    fake.close();
    await vi.waitFor(() => expect(manager.windowCount()).toBe(0));
    expect(app.state.exited).toBe(false);
  });

  it("asks about unsaved buffers and then about running work on one quit", async () => {
    const confirmClose = vi.fn(async () => true);
    const { app, setCount, resolve } = setupQuit("darwin", { queryActiveWork: async () => work, confirmClose });
    setCount(1);
    app.quit();
    expect(confirmClose).not.toHaveBeenCalled();
    resolve(true);
    await vi.waitFor(() => expect(confirmClose).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(app.state.exited).toBe(true));
  });

  it("forgets the quit when the renderer that was asked goes away", async () => {
    const { app, fake, setCount, quit } = setupQuit("darwin", { queryActiveWork: async () => idle });
    setCount(2);
    app.quit();
    expect(quit.isQuitting()).toBe(true);
    fake.emitContents("render-process-gone");
    expect(quit.isQuitting()).toBe(false);
  });

  it("keeps the app in the Dock on a red-button close of the last window on macOS", async () => {
    const { app, fake, manager, quit } = setupQuit("darwin", { queryActiveWork: async () => idle });
    fake.close();
    await vi.waitFor(() => expect(manager.windowCount()).toBe(0));
    expect(quit.isQuitting()).toBe(false);
    expect(app.state.quitCalls).toBe(0);
    expect(app.state.exited).toBe(false);
  });

  it("still quits on a red-button close of the last window on Linux, as before", async () => {
    const { app, fake } = setupQuit("linux", { queryActiveWork: async () => idle });
    fake.close();
    await vi.waitFor(() => expect(app.state.exited).toBe(true));
  });

  it("keeps a Linux app running in background mode after a red-button close, but an explicit quit still quits", async () => {
    const first = setupQuit("linux", { queryActiveWork: async () => idle }, true);
    first.fake.close();
    await vi.waitFor(() => expect(first.manager.windowCount()).toBe(0));
    expect(first.app.state.exited).toBe(false);

    const second = setupQuit("linux", { queryActiveWork: async () => idle }, true);
    second.app.quit();
    await vi.waitFor(() => expect(second.app.state.exited).toBe(true));
  });
});

describe("WindowManager agent request claim (UIA-17, UIA-E12)", () => {
  const eventOf = (win: ManagedWindow): IpcInvokeEventLike => ({ sender: win.webContents, senderFrame: win.webContents.mainFrame });

  it("grants a request to the most recently focused window only, once", async () => {
    const { manager, handlers, createdWindows } = createHarness();
    const first = manager.openWindow();
    const second = manager.openWindow();
    const claim = handlers.get(AGENT_UI_CLAIM_CHANNEL);
    expect(claim).toBeDefined();
    // The second window is the newest: the first is refused, the second is granted, and a repeat is refused.
    expect(await claim?.(eventOf(first), "r1")).toBe(false);
    expect(await claim?.(eventOf(second), "r1")).toBe(true);
    expect(await claim?.(eventOf(second), "r1")).toBe(false);
    // Focus moves the grant to the first window.
    createdWindows[0]?.emit("focus");
    expect(await claim?.(eventOf(second), "r2")).toBe(false);
    expect(await claim?.(eventOf(first), "r2")).toBe(true);
  });

  it("falls back to the next window when the focused one closes", async () => {
    const { manager, handlers, createdWindows } = createHarness();
    const first = manager.openWindow();
    manager.openWindow();
    createdWindows[1]?.closeAndReport();
    expect(await handlers.get(AGENT_UI_CLAIM_CHANNEL)?.(eventOf(first), "r1")).toBe(true);
  });

  it("refuses an untrusted sender and an id that is not a string", async () => {
    const { manager, handlers } = createHarness();
    const win = manager.openWindow();
    const claim = handlers.get(AGENT_UI_CLAIM_CHANNEL);
    expect(await claim?.({}, "r1")).toBe(false);
    expect(await claim?.({ sender: win.webContents, senderFrame: { url: "app://app/" } }, "r1")).toBe(false);
    expect(await claim?.(eventOf(win), 7)).toBe(false);
    expect(await claim?.(eventOf(win), "x".repeat(129))).toBe(false);
    expect(await claim?.(eventOf(win), "ok")).toBe(true);
  });
});
