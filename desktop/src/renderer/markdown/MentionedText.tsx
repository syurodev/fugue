import { Fragment, useMemo } from "react";
import { mentionSegments } from "../data";
import { FileBadge } from "./FileBadge";

/**
 * A user's message with its `@path` mentions drawn as file badges (FUG-261); everything else stays the plain text
 * the user wrote. Outside a session (no file reference scope) the badges are static, so this is safe anywhere.
 */
export function MentionedText({ text }: { readonly text: string }) {
  const segments = useMemo(() => mentionSegments(text), [text]);
  if (segments.length === 1 && segments[0]?.type === "text") return <>{text}</>;
  let offset = 0;
  return (
    <>
      {segments.map((seg) => {
        const key = offset;
        offset += seg.type === "text" ? seg.text.length : seg.raw.length;
        if (seg.type === "text") return <Fragment key={key}>{seg.text}</Fragment>;
        const lines = seg.line ? (seg.lineEnd ? `${seg.line}-${seg.lineEnd}` : String(seg.line)) : undefined;
        return <FileBadge key={key} path={seg.path} lines={lines} folder={seg.folder} />;
      })}
    </>
  );
}
