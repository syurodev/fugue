import { Avatar as AvatarPrimitive } from "@base-ui/react/avatar";
import type * as React from "react";
import { cn } from "./cn";

// shadcn base-nova `avatar`, with the kit's `cn`; the group and count parts are left out until a screen needs them.
function Avatar({ className, size = "default", ...props }: AvatarPrimitive.Root.Props & { size?: "default" | "sm" | "lg" }) {
  return (
    <AvatarPrimitive.Root
      data-slot="avatar"
      data-size={size}
      className={cn(
        "group/avatar relative flex size-8 shrink-0 rounded-full select-none after:absolute after:inset-0 after:rounded-full after:border after:border-border after:mix-blend-darken data-[size=lg]:size-10 data-[size=sm]:size-6 dark:after:mix-blend-lighten",
        className,
      )}
      {...props}
    />
  );
}

function AvatarFallback({ className, ...props }: AvatarPrimitive.Fallback.Props) {
  return (
    <AvatarPrimitive.Fallback
      data-slot="avatar-fallback"
      className={cn(
        "flex size-full items-center justify-center rounded-full bg-muted text-small text-muted-foreground group-data-[size=sm]/avatar:text-caption",
        className,
      )}
      {...props}
    />
  );
}

/** Sits on the avatar's lower-right rim, pushed out past the corner so it never covers the initials; the ring masks the avatar edge beneath it. A badge with children is a labelled pill sized by its text, without children a status dot. */
function AvatarBadge({ className, children, ...props }: React.ComponentProps<"span">) {
  const labelled = children !== undefined && children !== null;
  return (
    <span
      data-slot="avatar-badge"
      data-variant={labelled ? "label" : "dot"}
      className={cn(
        "absolute -right-1 -bottom-1 z-10 inline-flex items-center justify-center rounded-full ring-2 ring-surface-base select-none",
        labelled
          ? "h-3.5 min-w-3.5 bg-surface-raised px-xxs text-[9px] leading-none text-fg-muted"
          : "group-data-[size=sm]/avatar:size-2.5 group-data-[size=default]/avatar:size-3 group-data-[size=lg]/avatar:size-3.5",
        className,
      )}
      {...props}
    >
      {children}
    </span>
  );
}

export { Avatar, AvatarBadge, AvatarFallback };
