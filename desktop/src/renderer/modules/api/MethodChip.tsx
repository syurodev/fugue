// The method chip of a request (FUG-351): the short text a fixed width allows ("PTCH"), with the full method for a screen reader.

import { Badge } from "../../../kit";
import { methodChip, methodHue } from "./model/tree";

export function MethodChip({ method, className }: { readonly method: string; readonly className?: string }) {
  return (
    <Badge variant="hue" hue={methodHue(method)} code className={className} title={method === "" ? undefined : method}>
      <span aria-hidden>{methodChip(method)}</span>
      {method === "" ? null : <span className="sr-only">{method} </span>}
    </Badge>
  );
}
