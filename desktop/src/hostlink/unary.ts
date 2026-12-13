// One unary Connect call over an already-helloed HTTP/2 session, made by the hostlink itself (the active-work query, the export grant).
// Nothing a window sends goes through here.

import type http2 from "node:http2";

export interface UnaryAnswer {
  readonly status: number;
  readonly body: Uint8Array;
}

/** Sends `body` to `path` and returns the status and the whole answer, or null when the call timed out, broke or answered more than `maxBytes`. */
export function unaryRaw(session: http2.ClientHttp2Session, path: string, body: Uint8Array, timeoutMs: number, maxBytes: number): Promise<UnaryAnswer | null> {
  if (session.closed || session.destroyed) return Promise.resolve(null);
  return new Promise((resolve) => {
    let settled = false;
    const finish = (result: UnaryAnswer | null) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(result);
    };
    const req = session.request({
      ":method": "POST",
      ":path": path,
      "content-type": "application/proto",
      "connect-protocol-version": "1",
      "connect-accept-encoding": "identity",
      "accept-encoding": "identity",
    });
    const timer = setTimeout(() => {
      if (!req.closed && !req.destroyed) req.close();
      finish(null);
    }, timeoutMs);
    let status = 0;
    let total = 0;
    const chunks: Buffer[] = [];
    req.on("response", (headers) => {
      status = Number(headers[":status"] ?? 0);
    });
    req.on("data", (chunk: Buffer) => {
      total += chunk.length;
      if (total > maxBytes) {
        if (!req.closed && !req.destroyed) req.close();
        finish(null);
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => finish({ status, body: Buffer.concat(chunks) }));
    req.on("error", () => finish(null));
    req.on("close", () => finish(null));
    req.end(body);
  });
}
