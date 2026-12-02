import type * as React from "react";
import { cn } from "./cn";

// shadcn base-nova `skeleton`, with the kit's `cn` and soft-fill token.
function Skeleton({ className, ...props }: React.ComponentProps<"div">) {
  return <div data-slot="skeleton" className={cn("animate-pulse rounded-md bg-fill-soft", className)} {...props} />;
}

export { Skeleton };
