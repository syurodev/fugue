import type { ReactNode } from "react";

export function SectionLabel({ children, count }: { readonly children: ReactNode; readonly count?: number | string }) {
  return (
    <div className="flex items-center gap-xs px-md pt-sm text-caption font-medium text-fg-subtle">
      {children}
      {count !== undefined ? <span className="kit-tabular text-fg-subtle">{count}</span> : null}
    </div>
  );
}
