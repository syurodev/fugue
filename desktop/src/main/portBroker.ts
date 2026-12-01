// Hands MessagePorts to windows. The main process only creates the channel and
// passes the ends on: one to the hostlink, one to the renderer. It is never on
// the data path (ES-02, desktop-shell §4).
import type { MessagePortMain } from "electron";
import { APP_SCHEME } from "./appProtocol";

/** The part of a WebFrameMain the trust check reads. */
export interface FrameLike {
  readonly url: string;
}

/**
 * A port goes only to the main frame of the window, and only while that frame
 * shows `app://app/`. Subframes and any other page get nothing (ES-05).
 */
export function isTrustedSender(senderFrame: FrameLike | null | undefined, mainFrame: FrameLike): boolean {
  if (!senderFrame || senderFrame !== mainFrame) return false;
  let url: URL;
  try {
    url = new URL(senderFrame.url);
  } catch {
    return false;
  }
  return url.protocol === `${APP_SCHEME}:` && url.host === "app" && url.pathname === "/" && url.search === "" && url.hash === "";
}

export interface HostlinkHandle {
  postMessage(message: unknown, ports?: MessagePortMain[]): void;
}

export interface PortBrokerDeps {
  /** The hostlink process, started when needed. */
  hostlink(): HostlinkHandle;
  /** The hostlink process if one is running; never starts one. */
  runningHostlink(): HostlinkHandle | null;
  newChannel(): { port1: MessagePortMain; port2: MessagePortMain };
}

export class PortBroker {
  constructor(private readonly deps: PortBrokerDeps) {}

  /**
   * Serves a window's request for a port. Returns false, and sends nothing,
   * when the sender is not the window's trusted main frame. A new port of the
   * same window revokes the older one: the hostlink keys ports by window id,
   * closes the old end and cancels the streams that went over it.
   */
  grant(windowId: number, senderFrame: FrameLike | null | undefined, mainFrame: FrameLike, deliver: (port: MessagePortMain) => void): boolean {
    if (!isTrustedSender(senderFrame, mainFrame)) return false;
    const { port1, port2 } = this.deps.newChannel();
    this.deps.hostlink().postMessage({ t: "attach", windowId }, [port1]);
    deliver(port2);
    return true;
  }

  /** The window is gone: the hostlink drops its port and streams. */
  release(windowId: number): void {
    this.deps.runningHostlink()?.postMessage({ t: "detach", windowId });
  }
}
