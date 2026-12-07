import { Badge, cn } from "../../../kit";
import { entryTags, type MemoryEntryVM, type MemoryTagKey } from "../../data";

const TAG_PROPS: Readonly<Record<MemoryTagKey, { variant: "status" | "neutral"; status?: "warning" | "danger" }>> = {
  unverified: { variant: "status", status: "warning" },
  stale: { variant: "neutral" },
  invalid: { variant: "status", status: "danger" },
  superseded: { variant: "neutral" },
};

/** "Unverified", "May be outdated" and the validity tags of an entry; nothing for a clean entry. */
export function MemoryTags({ entry, className }: { readonly entry: Pick<MemoryEntryVM, "verified" | "freshness" | "validity">; readonly className?: string }) {
  const tags = entryTags(entry);
  if (tags.length === 0) return null;
  return (
    <span className={cn("flex flex-wrap items-center gap-xs", className)} data-part="memory-tags">
      {tags.map((tag) => (
        <Badge key={tag.key} {...TAG_PROPS[tag.key]} className="px-1.5 py-0 text-caption">
          {tag.label}
        </Badge>
      ))}
    </span>
  );
}
