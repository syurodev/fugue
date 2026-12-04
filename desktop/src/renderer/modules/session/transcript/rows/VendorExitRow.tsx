import { ChevronRight } from "lucide-react";
import { Banner, Collapsible, CollapsibleContent, CollapsibleTrigger } from "../../../../../kit";
import type { TranscriptItemVM } from "../../../../data";
import { useOpenState } from "../../viewStore";
import { useSessionContext } from "../SessionContext";
import { summarizeVendorExit } from "../vendorExitModel";
import { OutputBlock } from "./OutputBlock";

/**
 * A vendor process that ended by itself: an error card titled "Claude exited (code 1)". The stderr tail sits in a
 * section that starts closed and is shown as plain text in a code block, never as markdown or a link, because it
 * is untrusted vendor output. While the vault is locked the card says so instead of showing the details.
 */
export function VendorExitRow({ item }: { readonly item: TranscriptItemVM }) {
  const { vendor } = useSessionContext();
  const exit = summarizeVendorExit(item, vendor);
  const [open, setOpen] = useOpenState(`vendor-exit:${item.id}`, false);

  const message = exit.locked ? (
    "Unlock the vault to see the details."
  ) : exit.tail === "" ? (
    "The process ended on its own."
  ) : (
    <Collapsible open={open} onOpenChange={setOpen} className="flex min-w-0 flex-col gap-xs">
      <span>The process ended on its own.</span>
      <CollapsibleTrigger className="kit-focus-ring flex w-fit cursor-pointer items-center gap-xs rounded-xs text-small underline">
        <ChevronRight className="size-[var(--icon-sm)] transition-transform data-[panel-open]:rotate-90" aria-hidden />
        Last stderr output
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div className="flex min-w-0 flex-col gap-xs py-xs">
          <p className="m-0 text-small">Untrusted vendor text, shown as is.</p>
          <OutputBlock code={exit.tail} label="stderr" language="text" />
        </div>
      </CollapsibleContent>
    </Collapsible>
  );

  return (
    <div data-part="vendor-exit" data-locked={exit.locked}>
      <Banner kind="danger" title={exit.title} message={message} />
    </div>
  );
}
