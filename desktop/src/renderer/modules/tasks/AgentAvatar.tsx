import { Avatar, AvatarBadge, AvatarFallback } from "../../../kit";
import type { ThreadTone } from "../../data";
import { initialsOf } from "./teamText";

const DOT: Record<ThreadTone, string> = {
  info: "bg-status-info",
  success: "bg-status-success",
  warning: "bg-status-warning",
  danger: "bg-status-danger",
  neutral: "bg-icon-muted",
};

/** The agent's initials in the kit avatar, with a dot in the colour of its state. */
export function AgentAvatar({ name, tone, size = "sm" }: { readonly name: string; readonly tone?: ThreadTone; readonly size?: "default" | "sm" | "lg" }) {
  return (
    <Avatar size={size} aria-hidden>
      <AvatarFallback>{initialsOf(name)}</AvatarFallback>
      {tone ? <AvatarBadge className={DOT[tone]} /> : null}
    </Avatar>
  );
}
