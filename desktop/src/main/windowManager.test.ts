import type { MessagePortMain } from "electron";
import { describe, expect, it, vi } from "vitest";
import { WINDOW_CONTROL_CHANNELS } from "../shared/windowControls";
import { CloseGuard } from "./closeGuard";
import { PortBroker } from "./portBroker";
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
  emit(event: "maximize" | "unmaximize" | "closed"): void;
  emitClose(): { prevented: boolean };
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
      const { prevented } = emitClose();
      if (!prevented) {
        destroyed = true;
        emit("closed");
      }
    },
    getBounds: () => bounds,
    on: (event: string, listener: (...args: never[]) => void) => addListener(event, listener),
    emit: (event) => emit(event),
    emitClose,
    emitContents: (event, ...args) => {
      for (const fn of contentsListeners.get(event) ?? []) fn(...args);
    },
  };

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

function createHarness() {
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

  const handlers = new Map<string, (event: IpcInvokeEventLike) => unknown>();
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
    broker,
    queryActiveWork: async () => ({ activeSessions: 0, activeTeams: 0 }),
    confirmClose: async () => true,
    onAllWindowsClosed: onAllClosed,
  });

  manager.wireIpc(ipc);

  return { manager, handlers, sendHandlers, createdWindows, createdOptions, detachedIds, onAllClosed };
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
