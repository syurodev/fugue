// Hostlink utility-process coordinator: routes attach/detach window ports,
// asks main to autostart the host on HostNotRunningError (DA-07), manages
// the optional ClientKind.APP_BACKGROUND lease, and answers active-work queries
// for the close-last-window guard.

import type net from "node:net";
import { ClientKind } from "../gen/fugue/host/v1/hello_pb";
import { ExportGrantLedger, registerExportGrant } from "./exportGrants";
import { HostLink } from "./link";
import type { PortLike } from "./ports";
import { dialHost, HostNotRunningError, UntrustedHostError } from "./socket";

const ENSURE_HOST_TIMEOUT_MS = 12_000;
const BACKGROUND_RETRY_BASE_MS = 500;
const BACKGROUND_RETRY_MAX_MS = 10_000;

export interface HostlinkParentPort {
  postMessage(message: unknown): void;
}

export interface HostlinkAgentDeps {
  readonly parent: HostlinkParentPort;
  readonly clientName: string;
  readonly clientVersion: string;
  dial?: () => Promise<net.Socket>;
}

interface EnsureWaiter {
  resolve(): void;
  reject(err: Error): void;
  timer: ReturnType<typeof setTimeout>;
}

export class HostlinkAgent {
  readonly appLink: HostLink;
  private bgLink: HostLink | null = null;
  private bgEnabled = false;
  private bgRetryTimer: ReturnType<typeof setTimeout> | null = null;
  private bgAttempt = 0;
  private nextRequestId = 1;
  private readonly ensureWaiters = new Map<number, EnsureWaiter>();
  private readonly dialRaw: () => Promise<net.Socket>;
  private readonly exportGrants = new ExportGrantLedger();

  constructor(private readonly deps: HostlinkAgentDeps) {
    this.dialRaw = deps.dial ?? (() => dialHost());
    this.appLink = new HostLink({
      dial: () => this.dialWithAutostart(),
      clientName: deps.clientName,
      clientVersion: deps.clientVersion,
      clientKind: ClientKind.APP,
      requestGuard: (windowId, path, body) => this.exportGrants.guard(windowId, path, body),
    });
  }

  private async dialWithAutostart(): Promise<net.Socket> {
    try {
      return await this.dialRaw();
    } catch (err) {
      if (!(err instanceof HostNotRunningError)) throw err;
      await this.requestEnsureHost();
      return this.dialRaw();
    }
  }

  private requestEnsureHost(): Promise<void> {
    const requestId = this.nextRequestId++;
    return new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.ensureWaiters.delete(requestId);
        reject(new Error("host startup timed out"));
      }, ENSURE_HOST_TIMEOUT_MS);
      this.ensureWaiters.set(requestId, { resolve, reject, timer });
      this.deps.parent.postMessage({ t: "ensure-host", requestId });
    });
  }

  handleMessage(raw: unknown, ports: readonly PortLike[] = []): void {
    if (typeof raw !== "object" || raw === null) return;
    const msg = raw as Record<string, unknown>;
    switch (msg.t) {
      case "attach": {
        if (typeof msg.windowId === "number" && ports[0]) {
          this.appLink.attach(msg.windowId, ports[0]);
        }
        return;
      }
      case "detach": {
        if (typeof msg.windowId === "number") {
          this.appLink.detach(msg.windowId);
          this.exportGrants.dropWindow(msg.windowId);
        }
        return;
      }
      case "register-export-grant": {
        this.handleRegisterExportGrant(msg);
        return;
      }
      case "drop-app-lease": {
        this.appLink.dropConnection();
        return;
      }
      case "host-ready": {
        if (typeof msg.requestId === "number") {
          const waiter = this.ensureWaiters.get(msg.requestId);
          if (waiter) {
            this.ensureWaiters.delete(msg.requestId);
            clearTimeout(waiter.timer);
            waiter.resolve();
          }
        }
        return;
      }
      case "host-error": {
        if (typeof msg.requestId === "number") {
          const waiter = this.ensureWaiters.get(msg.requestId);
          if (waiter) {
            this.ensureWaiters.delete(msg.requestId);
            clearTimeout(waiter.timer);
            const message = typeof msg.message === "string" ? msg.message : "host startup failed";
            waiter.reject(new Error(message));
          }
        }
        return;
      }
      case "set-background": {
        if (typeof msg.enabled === "boolean") {
          this.setBackground(msg.enabled);
        }
        return;
      }
      case "query-active-work": {
        if (typeof msg.requestId === "number") {
          const requestId = msg.requestId;
          void this.appLink.queryActiveWork().then((counts) => {
            this.deps.parent.postMessage({
              t: "active-work",
              requestId,
              activeSessions: counts.activeSessions,
              activeTeams: counts.activeTeams,
            });
          });
        }
        return;
      }
    }
  }

  /** The main process chose a file in the save dialog: ask the host for its grant and answer main with the token (FUG-306). */
  private handleRegisterExportGrant(msg: Record<string, unknown>): void {
    const { requestId, windowId, sessionId, workspaceId, path, overwriteAllowed } = msg;
    if (typeof requestId !== "number") return;
    if (
      typeof windowId !== "number" ||
      typeof sessionId !== "string" ||
      typeof workspaceId !== "string" ||
      typeof path !== "string" ||
      typeof overwriteAllowed !== "boolean"
    ) {
      this.deps.parent.postMessage({ t: "export-grant", requestId, ok: false, code: "invalid_argument" });
      return;
    }
    void registerExportGrant(this.appLink, this.exportGrants, { windowId, sessionId, workspaceId, path, overwriteAllowed }).then((outcome) => {
      this.deps.parent.postMessage({ t: "export-grant", requestId, ...outcome });
    });
  }

  setBackground(enabled: boolean): void {
    this.bgEnabled = enabled;
    if (!enabled) {
      if (this.bgRetryTimer) {
        clearTimeout(this.bgRetryTimer);
        this.bgRetryTimer = null;
      }
      this.bgAttempt = 0;
      this.bgLink?.close();
      this.bgLink = null;
      return;
    }
    if (!this.bgLink) {
      this.bgLink = new HostLink({
        dial: () => this.dialWithAutostart(),
        clientName: this.deps.clientName,
        clientVersion: this.deps.clientVersion,
        clientKind: ClientKind.APP_BACKGROUND,
        onConnect: () => {
          this.bgAttempt = 0;
        },
        onDisconnect: () => {
          if (this.bgEnabled) this.scheduleBackgroundConnect();
        },
      });
    }
    void this.connectBackground();
  }

  private async connectBackground(): Promise<void> {
    if (!this.bgEnabled || !this.bgLink) return;
    try {
      await this.bgLink.ensureConnected();
    } catch (err) {
      if (!this.bgEnabled) return;
      if (err instanceof UntrustedHostError) return;
      this.scheduleBackgroundConnect();
    }
  }

  private scheduleBackgroundConnect(): void {
    if (!this.bgEnabled || this.bgRetryTimer) return;
    const delay = Math.min(BACKGROUND_RETRY_MAX_MS, BACKGROUND_RETRY_BASE_MS * 2 ** Math.min(this.bgAttempt, 5));
    this.bgAttempt++;
    this.bgRetryTimer = setTimeout(() => {
      this.bgRetryTimer = null;
      void this.connectBackground();
    }, delay);
  }

  close(): void {
    this.setBackground(false);
    for (const waiter of this.ensureWaiters.values()) {
      clearTimeout(waiter.timer);
      waiter.reject(new Error("hostlink closing"));
    }
    this.ensureWaiters.clear();
    this.appLink.close();
  }
}
