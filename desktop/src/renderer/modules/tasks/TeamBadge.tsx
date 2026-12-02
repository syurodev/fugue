import { Badge, type StatusKind } from "../../../kit";
import type { BadgeStyle } from "../../data";

/** A state badge in the colours the spec names: info, success, warning, danger, violet, grey. */
export function StateBadge({ style }: { readonly style: Pick<BadgeStyle, "label" | "tone"> }) {
  const { tone, label } = style;
  if (tone === "neutral") return <Badge>{label}</Badge>;
  if (tone === "violet")
    return (
      <Badge variant="hue" hue="violet">
        {label}
      </Badge>
    );
  const status: StatusKind = tone;
  return (
    <Badge variant="status" status={status}>
      {label}
    </Badge>
  );
}
