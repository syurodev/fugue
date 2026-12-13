import type { ActiveWorkCount } from "../hostlink/activity";
import { AGENT_UI_CLAIM_CHANNEL } from "../shared/agentUi";
import { WINDOW_CONTROL_CHANNELS } from "../shared/windowControls";
import { type AgentUiFocus, createAgentUiFocus } from "./agentUiFocus";
import type { CloseGuard, ClosePromptText } from "./closeGuard";
import { type FrameLike, isTrustedSender, type PortBroker } from "./portBroker";
import type { QuitSequence } from "./quitSequence";
import { UnsavedGate } from "./unsavedGate";
import type { WindowConfigOptions } from "./windowConfig";

const CASCADE_OFFSET_PX = 28;

export interface WebContentsLike {
  readonly mainFrame: FrameLike;
  isDestroyed(): boolean;
  send(channel: string, ...args: unknown[]): void;
  on(event: "render-process-gone" | "unresponsive", listener: () => void): unknown;
  on(event: "did-start-navigation", listener: (details: { readonly isMainFrame: boolean; readonly isSameDocument: boolean }) => void): unknown;
}

export interface ManagedWindow {
  readonly id: number;
  readonly webContents: WebContentsLike;
  isDestroyed(): boolean;
  isMaximized(): boolean;
  minimize(): void;
  maximize(): void;
  unmaximize(): void;
  close(): void;
  getBounds(): { x: number; y: number; width: number; height: number };
  on(event: "maximize" | "unmaximize" | "focus" | "closed", listener: () => void): unknown;
  on(event: "close", listener: (event: { preventDefault(): void }) => void): unknown;
}

export interface IpcInvokeEventLike {
  readonly sender?: WebContentsLike | null;
  readonly senderFrame?: FrameLike | null;
}

export interface IpcMainHandleLike {
  handle(channel: string, listener: (event: IpcInvokeEventLike, ...args: unknown[]) => unknown): void;
}

export interface IpcMainOnLike {
  on(channel: string, listener: (event: IpcInvokeEventLike, ...args: unknown[]) => void): void;
}

export interface WindowManagerDeps {
  createWindow(options?: WindowConfigOptions): ManagedWindow;
  fromWebContents(contents: WebContentsLike): ManagedWindow | null;
  closeGuard: CloseGuard;
  /** Shared with the app events: a cancelled guard voids the quit in progress. */
  quit: QuitSequence;
  broker: PortBroker;
  queryActiveWork(): Promise<ActiveWorkCount>;
  confirmClose(win: ManagedWindow, prompt: ClosePromptText): Promise<boolean>;
  onAllWindowsClosed?(): void;
  /** The clock of the agent request claims; the system clock when unset. */
  now?(): number;
}

export class WindowManager {
  private readonly windows = new Map<number, ManagedWindow>();
  private readonly unsavedGate = new UnsavedGate();
  private readonly agentUi: AgentUiFocus;

  constructor(private readonly deps: WindowManagerDeps) {
    this.agentUi = createAgentUiFocus(deps.now ?? Date.now);
  }

  windowCount(): number {
    return this.windows.size;
  }

  getWindow(windowId: number): ManagedWindow | undefined {
    return this.windows.get(windowId);
  }

  listWindowIds(): number[] {
    return [...this.windows.keys()];
  }

  /**
   * Validates that an IPC event originated from the trusted `app://app/` main
   * frame of an active managed window (ES-05, DA-10).
   */
  resolveTrustedWindow(event: IpcInvokeEventLike): ManagedWindow | null {
    const contents = event.sender;
    if (!contents || contents.isDestroyed()) return null;
    if (!isTrustedSender(event.senderFrame, contents.mainFrame)) return null;
    const win = this.deps.fromWebContents(contents);
    if (!win || win.isDestroyed()) return null;
    if (!this.windows.has(win.id)) return null;
    return win;
  }

  openWindow(parentWin?: ManagedWindow): ManagedWindow {
    const options = this.nextWindowOptions(parentWin);
    const win = this.deps.createWindow(options);
    const id = win.id;
    this.windows.set(id, win);
    this.agentUi.opened(id);
    win.on("focus", () => this.agentUi.focused(id));

    const notifyMaximized = (maximized: boolean) => {
      if (!win.isDestroyed() && !win.webContents.isDestroyed()) {
        win.webContents.send(WINDOW_CONTROL_CHANNELS.maximizedChanged, maximized);
      }
    };

    win.on("maximize", () => notifyMaximized(true));
    win.on("unmaximize", () => notifyMaximized(false));

    // A renderer that crashed, hung or reloaded cannot answer the unsaved-changes question, and the count it reported belongs to a
    // page that is gone: forget both, or the window could never be closed.
    const forgetUnsaved = () => {
      this.unsavedGate.reset(id);
      this.deps.quit.cancel();
    };
    win.webContents.on("render-process-gone", forgetUnsaved);
    win.webContents.on("unresponsive", forgetUnsaved);
    win.webContents.on("did-start-navigation", (details) => {
      if (details.isMainFrame && !details.isSameDocument) forgetUnsaved();
    });

    win.on("close", (event) => {
      const verdict = this.unsavedGate.onClose(id);
      if (verdict !== "pass") {
        event.preventDefault();
        if (!win.webContents.isDestroyed()) {
          win.webContents.send(WINDOW_CONTROL_CHANNELS.closeRequested);
        }
        return;
      }
      void this.deps.closeGuard.handleWindowClose({
        windowId: id,
        windowCount: this.windows.size,
        preventDefault: () => event.preventDefault(),
        closeWindow: () => {
          if (win.isDestroyed()) return;
          // CloseGuard only gets here after the unsaved gate passed; its re-close must not be gated again.
          this.unsavedGate.confirm(id);
          win.close();
        },
        queryActiveWork: () => this.deps.queryActiveWork(),
        confirmDialog: (prompt) => this.deps.confirmClose(win, prompt),
        onCancelled: () => this.deps.quit.cancel(),
      });
    });

    win.on("closed", () => {
      this.windows.delete(id);
      this.agentUi.closed(id);
      this.unsavedGate.clearWindow(id);
      this.deps.closeGuard.clearWindow(id);
      this.deps.broker.release(id);
      if (this.windows.size === 0) {
        this.deps.onAllWindowsClosed?.();
      }
    });

    return win;
  }

  /**
   * Registers the strictly allowlisted window control IPC handlers. Every
   * handler validates the sender frame and window before touching BrowserWindow.
   */
  wireIpc(ipc: IpcMainHandleLike & IpcMainOnLike): void {
    ipc.on(WINDOW_CONTROL_CHANNELS.setUnsavedCount, (event, count) => {
      const win = this.resolveTrustedWindow(event);
      if (!win) return;
      this.unsavedGate.setCount(win.id, count);
    });

    ipc.on(WINDOW_CONTROL_CHANNELS.resolveClose, (event, proceed) => {
      const win = this.resolveTrustedWindow(event);
      if (!win) return;
      if (this.unsavedGate.resolve(win.id, proceed === true)) win.close();
      else if (proceed !== true) this.deps.quit.cancel();
    });

    ipc.handle(WINDOW_CONTROL_CHANNELS.minimize, (event) => {
      const win = this.resolveTrustedWindow(event);
      if (!win) return;
      win.minimize();
    });

    ipc.handle(WINDOW_CONTROL_CHANNELS.toggleMaximize, (event) => {
      const win = this.resolveTrustedWindow(event);
      if (!win) return false;
      if (win.isMaximized()) {
        win.unmaximize();
      } else {
        win.maximize();
      }
      return win.isMaximized();
    });

    ipc.handle(WINDOW_CONTROL_CHANNELS.close, (event) => {
      const win = this.resolveTrustedWindow(event);
      if (!win) return;
      win.close();
    });

    ipc.handle(WINDOW_CONTROL_CHANNELS.isMaximized, (event) => {
      const win = this.resolveTrustedWindow(event);
      if (!win) return false;
      return win.isMaximized();
    });

    // Which window handles an agent request (UIA-17): only the trusted app frame may ask, with a short string id.
    ipc.handle(AGENT_UI_CLAIM_CHANNEL, (event, requestId) => {
      const win = this.resolveTrustedWindow(event);
      if (!win || typeof requestId !== "string") return false;
      return this.agentUi.claim(win.id, requestId);
    });

    ipc.handle(WINDOW_CONTROL_CHANNELS.newWindow, (event) => {
      const win = this.resolveTrustedWindow(event);
      if (!win) return null;
      const created = this.openWindow(win);
      return created.id;
    });
  }

  private nextWindowOptions(parentWin?: ManagedWindow): WindowConfigOptions | undefined {
    if (!parentWin || parentWin.isDestroyed()) return undefined;
    const bounds = parentWin.getBounds();
    return {
      x: bounds.x + CASCADE_OFFSET_PX,
      y: bounds.y + CASCADE_OFFSET_PX,
    };
  }
}
