// Connect streaming envelope: 1 byte flags, 4 byte big-endian length, payload.
export const FLAG_END_STREAM = 0x02;
export const MAX_MESSAGE_BYTES = 64 * 1024 * 1024;

export function frame(flags: number, payload: Uint8Array): Uint8Array {
  const out = new Uint8Array(5 + payload.length);
  out[0] = flags;
  new DataView(out.buffer).setUint32(1, payload.length, false);
  out.set(payload, 5);
  return out;
}

export interface Envelope {
  flags: number;
  data: Uint8Array;
}

/** Incremental envelope parser. Complete messages inside one chunk are
 * returned as views (no copy). A message split across chunks is assembled in
 * one buffer allocated from its length prefix, so a large message costs one
 * copy of its bytes, not one per chunk. */
export class EnvelopeReader {
  private hdr = new Uint8Array(5);
  private hdrLen = 0;
  private acc: Uint8Array | null = null;
  private filled = 0;

  /** Bytes held for an envelope that is not complete yet. */
  get pending(): number {
    return this.acc ? this.filled : this.hdrLen;
  }

  push(chunk: Uint8Array): Envelope[] {
    const out: Envelope[] = [];
    let pos = 0;
    while (pos < chunk.length) {
      if (this.acc) {
        const n = Math.min(this.acc.length - this.filled, chunk.length - pos);
        this.acc.set(chunk.subarray(pos, pos + n), this.filled);
        this.filled += n;
        pos += n;
        if (this.filled === this.acc.length) {
          out.push({ flags: this.acc[0]!, data: this.acc.subarray(5) });
          this.acc = null;
          this.filled = 0;
        }
        continue;
      }
      let header: Uint8Array;
      if (this.hdrLen === 0 && chunk.length - pos >= 5) {
        header = chunk.subarray(pos, pos + 5);
        pos += 5;
      } else {
        const n = Math.min(5 - this.hdrLen, chunk.length - pos);
        this.hdr.set(chunk.subarray(pos, pos + n), this.hdrLen);
        this.hdrLen += n;
        pos += n;
        if (this.hdrLen < 5) break;
        header = this.hdr;
        this.hdrLen = 0;
      }
      const len = new DataView(header.buffer, header.byteOffset + 1, 4).getUint32(0, false);
      if (len > MAX_MESSAGE_BYTES) throw new Error("envelope too large");
      const flags = header[0]!;
      if (chunk.length - pos >= len) {
        out.push({ flags, data: chunk.subarray(pos, pos + len) });
        pos += len;
      } else {
        this.acc = new Uint8Array(5 + len);
        this.acc[0] = flags;
        this.filled = 5;
        const n = chunk.length - pos;
        this.acc.set(chunk.subarray(pos), this.filled);
        this.filled += n;
        pos += n;
      }
    }
    return out;
  }
}
