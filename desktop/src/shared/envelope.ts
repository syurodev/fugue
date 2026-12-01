// Connect streaming envelope: one flags byte, a four byte big-endian length,
// then the payload (connect protocol, "Streaming-Message" framing).

/** Set on the last envelope of a stream; its payload is JSON (error and metadata). */
export const FLAG_END_STREAM = 0x02;

/** Header size of every envelope. */
export const HEADER_BYTES = 5;

/**
 * Largest envelope payload either side accepts. The host caps what it sends
 * far lower (HA-07); this only keeps a corrupt length prefix from allocating
 * gigabytes.
 */
export const MAX_ENVELOPE_BYTES = 64 * 1024 * 1024;

export class EnvelopeError extends Error {
  override readonly name = "EnvelopeError";
}

/** Wraps one payload into an envelope. */
export function frame(flags: number, payload: Uint8Array): Uint8Array {
  const out = new Uint8Array(HEADER_BYTES + payload.length);
  out[0] = flags;
  new DataView(out.buffer).setUint32(1, payload.length, false);
  out.set(payload, HEADER_BYTES);
  return out;
}

export interface Envelope {
  flags: number;
  data: Uint8Array;
}

function lengthOf(header: Uint8Array): number {
  return new DataView(header.buffer, header.byteOffset + 1, 4).getUint32(0, false);
}

/**
 * Incremental envelope parser. Envelopes that sit whole inside one chunk come
 * back as views of that chunk (no copy). An envelope split across chunks is
 * assembled in one buffer sized from its length prefix, so a large message
 * costs one copy of its bytes and not one per chunk.
 */
export class EnvelopeReader {
  private readonly header = new Uint8Array(HEADER_BYTES);
  private headerLen = 0;
  private body: Uint8Array | null = null;
  private filled = 0;

  /** Bytes held for an envelope that is not complete yet, header included. */
  get pending(): number {
    return this.body ? this.filled : this.headerLen;
  }

  push(chunk: Uint8Array): Envelope[] {
    const out: Envelope[] = [];
    let pos = 0;
    while (pos < chunk.length) {
      if (this.body) {
        pos += this.fill(chunk, pos);
        if (this.filled === this.body.length) {
          out.push({ flags: this.body[0] ?? 0, data: this.body.subarray(HEADER_BYTES) });
          this.body = null;
          this.filled = 0;
        }
        continue;
      }
      let header: Uint8Array;
      if (this.headerLen === 0 && chunk.length - pos >= HEADER_BYTES) {
        header = chunk.subarray(pos, pos + HEADER_BYTES);
        pos += HEADER_BYTES;
      } else {
        const n = Math.min(HEADER_BYTES - this.headerLen, chunk.length - pos);
        this.header.set(chunk.subarray(pos, pos + n), this.headerLen);
        this.headerLen += n;
        pos += n;
        if (this.headerLen < HEADER_BYTES) break;
        header = this.header;
        this.headerLen = 0;
      }
      const length = lengthOf(header);
      if (length > MAX_ENVELOPE_BYTES) throw new EnvelopeError(`envelope of ${length} bytes exceeds the limit`);
      const flags = header[0] ?? 0;
      if (chunk.length - pos >= length) {
        out.push({ flags, data: chunk.subarray(pos, pos + length) });
        pos += length;
        continue;
      }
      this.body = new Uint8Array(HEADER_BYTES + length);
      this.body[0] = flags;
      this.filled = HEADER_BYTES;
      pos += this.fill(chunk, pos);
    }
    return out;
  }

  private fill(chunk: Uint8Array, pos: number): number {
    if (!this.body) return 0;
    const n = Math.min(this.body.length - this.filled, chunk.length - pos);
    this.body.set(chunk.subarray(pos, pos + n), this.filled);
    this.filled += n;
    return n;
  }
}

/**
 * Reads only envelope headers, never payloads, to learn whether a response
 * stream ended with an end-stream envelope. Keeps no payload bytes, so it is
 * safe to run on every chunk the hostlink relays.
 */
export class EndStreamScanner {
  private readonly header = new Uint8Array(HEADER_BYTES);
  private headerLen = 0;
  private remaining = 0;
  private endFlagged = false;
  private ended = false;

  /** True once a whole end-stream envelope has passed. */
  get sawEnd(): boolean {
    return this.ended;
  }

  /** True while an envelope is cut off by the end of the data so far. */
  get midEnvelope(): boolean {
    return this.headerLen > 0 || this.remaining > 0;
  }

  push(chunk: Uint8Array): void {
    let pos = 0;
    while (pos < chunk.length && !this.ended) {
      if (this.remaining > 0) {
        const n = Math.min(this.remaining, chunk.length - pos);
        this.remaining -= n;
        pos += n;
        if (this.remaining === 0 && this.endFlagged) this.ended = true;
        continue;
      }
      const n = Math.min(HEADER_BYTES - this.headerLen, chunk.length - pos);
      this.header.set(chunk.subarray(pos, pos + n), this.headerLen);
      this.headerLen += n;
      pos += n;
      if (this.headerLen < HEADER_BYTES) break;
      this.headerLen = 0;
      const length = lengthOf(this.header);
      if (length > MAX_ENVELOPE_BYTES) throw new EnvelopeError(`envelope of ${length} bytes exceeds the limit`);
      this.endFlagged = ((this.header[0] ?? 0) & FLAG_END_STREAM) !== 0;
      this.remaining = length;
      if (length === 0 && this.endFlagged) this.ended = true;
    }
  }
}
