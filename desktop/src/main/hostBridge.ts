// Main-process bridge to the hostlink utility process: services `ensure-host`
// autostart requests from hostlink and queries active work for CloseGuard.

import type { ActiveWorkCount } from "../hostlink/activity";
import type { HostLifecycle } from "./hostLifecycle";
import type { HostlinkHandle } from "./portBroker";

const QUERY_ACTIVE_WORK_TIMEOUT_MS = 1500;

export interface HostlinkBridgeTarget extends HostlinkHandle {
  on?(event: "message", listener: (message: unknown) => void): void;
}

export class HostBridge {
  private nextRequestId = 1;
  private readonly activeWorkWaiters = new Map<number, { resolve(c: ActiveWorkCount): void; timer: ReturnType<typeof setTimeout> }>();

  constructor(
    private readonly lifecycle: HostLifecycle,
    private readonly getHostlink: () => HostlinkBridgeTarget | null,
  ) {}

  attach(child: HostlinkBridgeTarget): void {
    child.on?.("message", (data) => {
      this.handleHostlinkMessage(child, data);
    });
  }

  handleHostlinkMessage(child: HostlinkBridgeTarget, raw: unknown): void {
    if (typeof raw !== "object" || raw === null) return;
    const msg = raw as Record<string, unknown>;
    switch (msg.t) {
      case "ensure-host": {
        if (typeof msg.requestId !== "number") return;
        const requestId = msg.requestId;
        void this.lifecycle.ensureHost().then(
          () => {
            child.postMessage({ t: "host-ready", requestId });
          },
          (err: unknown) => {
            const message = err instanceof Error ? err.message : String(err);
            child.postMessage({ t: "host-error", requestId, message });
          },
        );
        return;
      }
      case "active-work": {
        if (typeof msg.requestId !== "number") return;
        const waiter = this.activeWorkWaiters.get(msg.requestId);
        if (!waiter) return;
        this.activeWorkWaiters.delete(msg.requestId);
        clearTimeout(waiter.timer);
        const activeSessions = typeof msg.activeSessions === "number" ? msg.activeSessions : 0;
        const activeTeams = typeof msg.activeTeams === "number" ? msg.activeTeams : 0;
        waiter.resolve({ activeSessions, activeTeams });
        return;
      }
    }
  }

  queryActiveWork(timeoutMs: number = QUERY_ACTIVE_WORK_TIMEOUT_MS): Promise<ActiveWorkCount> {
    const child = this.getHostlink();
    if (!child) return Promise.resolve({ activeSessions: 0, activeTeams: 0 });
    const requestId = this.nextRequestId++;
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.activeWorkWaiters.delete(requestId);
        resolve({ activeSessions: 0, activeTeams: 0 });
      }, timeoutMs);
      this.activeWorkWaiters.set(requestId, { resolve, timer });
      try {
        child.postMessage({ t: "query-active-work", requestId });
      } catch {
        this.activeWorkWaiters.delete(requestId);
        clearTimeout(timer);
        resolve({ activeSessions: 0, activeTeams: 0 });
      }
    });
  }

  setBackground(enabled: boolean): void {
    this.getHostlink()?.postMessage({ t: "set-background", enabled });
  }

  dropAppLease(): void {
    this.getHostlink()?.postMessage({ t: "drop-app-lease" });
  }

  clearPending(): void {
    for (const waiter of this.activeWorkWaiters.values()) {
      clearTimeout(waiter.timer);
      waiter.resolve({ activeSessions: 0, activeTeams: 0 });
    }
    this.activeWorkWaiters.clear();
  }
}
