// Messages on the renderer <-> utility MessagePort (variant B).
export type PortReq =
  | { t: "open"; id: number; path: string; stream: boolean; body: Uint8Array }
  | { t: "credit"; id: number; bytes: number }
  | { t: "cancel"; id: number }
  | { t: "stats" };

export type PortRes =
  | { t: "head"; id: number; status: number }
  | { t: "data"; id: number; buf: Uint8Array }
  | { t: "end"; id: number }
  | { t: "err"; id: number; code: string; message: string }
  | { t: "stats"; stats: ProxyStats };

export interface ProxyStats {
  bufferedBytesMax: number;
  bytesIn: number;
  bytesOut: number;
  flushes: number;
  pauses: number;
  rejected: number;
  loopDelayP99Ms: number;
  loopDelayMaxMs: number;
  openStreams: number;
}

/** Initial receive credit a client grants per stream (bytes). */
export const INITIAL_CREDIT = 1 << 20;
export const FLUSH_MS = 16;
export const FLUSH_BYTES = 64 * 1024;
