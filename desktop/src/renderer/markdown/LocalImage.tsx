import { createContext, useContext } from "react";
import { type LocalImageState, localPathOf, shortPath, useLocalImage } from "../data";

/** The workspace and root a local image path is read against; the transcript supplies it, other places have none. */
export interface LocalImageScope {
  readonly workspaceId: string;
  readonly rootName: string;
}

export const LocalImageScopeContext = createContext<LocalImageScope | null>(null);

/** What a local image looks like in each state: the image from its blob URL, or the alt text with a short path. */
export function LocalImageView({ state, alt, path }: { readonly state: LocalImageState; readonly alt?: string; readonly path: string }) {
  if (state.status === "ready") {
    return (
      <img
        src={state.url}
        alt={alt ?? ""}
        width={state.width}
        height={state.height}
        loading="lazy"
        data-part="local-image"
        className="h-auto max-w-full rounded-md"
      />
    );
  }
  const label = alt || "no description";
  return (
    <span data-part="local-image-fallback" data-state={state.status} className="text-fg-muted">
      [image: {label}
      {state.status === "refused" ? <span title="This image could not be shown"> · {shortPath(path)}</span> : null}]
    </span>
  );
}

/**
 * A local image of a message. The path is data from the transcript: the host reads it (workspace roots and
 * the user's temp files only) and the bytes are shown from a `blob:` URL revoked when this goes away.
 */
export function LocalImage({ src, alt }: { readonly src: string; readonly alt?: string }) {
  const scope = useContext(LocalImageScopeContext);
  const state = useLocalImage(scope?.workspaceId ?? "", scope?.rootName ?? "", src);
  return <LocalImageView state={state} alt={alt} path={localPathOf(src) ?? src} />;
}
