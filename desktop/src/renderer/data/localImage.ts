// Local images in transcript markdown (FUG-156, host-api §5.4 v0.26, renderer §10.1). The path in a
// message is untrusted data: it never becomes an `src`. The host decides whether to read it; the bytes
// become a `blob:` URL that lives exactly as long as the image on screen.

import { ConnectError } from "@connectrpc/connect";
import { publicCodeOf } from "../rpc/errorDetails";
import type { WorkspaceClient } from "./workspaceMappers";

/** What the host returned for one image. */
export interface LocalImageData {
  readonly data: Uint8Array;
  readonly mediaType: string;
  readonly width: number;
  readonly height: number;
}

/** Why the image is not shown. `refused` is a host refusal (`image.*`); `failed` is anything else (host away, bad reply). */
export type LocalImageRefusal = "path_not_allowed" | "not_found" | "too_large" | "unsupported_type" | "failed";

export type LocalImageState =
  | { readonly status: "loading" }
  | { readonly status: "ready"; readonly url: string; readonly width: number; readonly height: number }
  | { readonly status: "refused"; readonly reason: LocalImageRefusal };

/** A read the loader runs; rejects with `LocalImageError`. */
export type LocalImageRead = () => Promise<LocalImageData>;

/** The two calls the loader makes on the page's URL factory (`URL.createObjectURL` and `URL.revokeObjectURL`). */
export interface ObjectUrls {
  create(blob: Blob): string;
  revoke(url: string): void;
}

export class LocalImageError extends Error {
  constructor(readonly reason: LocalImageRefusal) {
    super(`local image refused: ${reason}`);
    this.name = "LocalImageError";
  }
}

const REFUSALS: Readonly<Record<string, LocalImageRefusal>> = {
  "image.path_not_allowed": "path_not_allowed",
  "image.not_found": "not_found",
  "image.too_large": "too_large",
  "image.unsupported_type": "unsupported_type",
};

/** Reads one image through the host. Rejects with a `LocalImageError`; no message carries the path or bytes. */
export function createLocalImageReader(client: WorkspaceClient) {
  return async (workspaceId: string, rootName: string, path: string): Promise<LocalImageData> => {
    try {
      const res = await client.readLocalImage({ workspaceId, rootName, path });
      return { data: res.data, mediaType: res.mediaType, width: res.width, height: res.height };
    } catch (error) {
      const code = error instanceof ConnectError ? publicCodeOf(error) : undefined;
      throw new LocalImageError((code && REFUSALS[code]) || "failed");
    }
  };
}

/**
 * The path a markdown `src` names: `file:` URLs lose the scheme (a host part other than empty or
 * `localhost` is refused), everything else is the path as written. `null` means do not ask the host.
 */
export function localPathOf(src: string): string | null {
  const trimmed = src.trim();
  if (!/^file:/i.test(trimmed)) return trimmed === "" ? null : trimmed;
  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    return null;
  }
  if (url.hostname !== "" && url.hostname !== "localhost") return null;
  try {
    return decodeURIComponent(url.pathname);
  } catch {
    return null;
  }
}

/** A short form of a path for the fallback line: the last two segments, with a leading ellipsis when cut. */
export function shortPath(path: string): string {
  const parts = path.split(/[\\/]+/).filter((p) => p !== "" && p !== ".");
  const tail = parts.slice(-2).join("/");
  const cut = tail.length > 48 ? `${tail.slice(0, 47)}…` : tail;
  return parts.length > 2 || path.startsWith("/") ? `…/${cut}` : cut;
}

export interface LocalImageHandle {
  state(): LocalImageState;
  subscribe(listener: () => void): () => void;
  /** Revokes the object URL; a read still in flight is dropped without making one. */
  dispose(): void;
}

/** Runs one read and owns the object URL it produces. Framework free so its lifetime is testable. */
export function loadLocalImage(read: LocalImageRead, urls: ObjectUrls): LocalImageHandle {
  let current: LocalImageState = { status: "loading" };
  let url: string | null = null;
  let disposed = false;
  const listeners = new Set<() => void>();
  const set = (next: LocalImageState) => {
    current = next;
    for (const l of [...listeners]) l();
  };
  read().then(
    (image) => {
      if (disposed) return;
      url = urls.create(new Blob([image.data as Uint8Array<ArrayBuffer>], { type: image.mediaType }));
      set({ status: "ready", url, width: image.width, height: image.height });
    },
    (error: unknown) => {
      if (disposed) return;
      set({ status: "refused", reason: error instanceof LocalImageError ? error.reason : "failed" });
    },
  );
  return {
    state: () => current,
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    dispose() {
      disposed = true;
      listeners.clear();
      if (url !== null) urls.revoke(url);
      url = null;
    },
  };
}
