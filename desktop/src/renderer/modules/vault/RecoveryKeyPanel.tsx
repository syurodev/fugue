import { useMemo, useState } from "react";
import { Button, Checkbox, PanelCard } from "../../../kit";

const decoder = new TextDecoder();

/**
 * Shows the recovery key a setup returned, once. Leaving takes an explicit
 * confirmation that it is stored; the bytes are zeroed on the way out and the
 * key is never written to client storage.
 */
export function RecoveryKeyPanel({ recoveryKey, onDone }: { readonly recoveryKey: Uint8Array; readonly onDone: () => void }) {
  const [saved, setSaved] = useState(false);
  const text = useMemo(() => decoder.decode(recoveryKey), [recoveryKey]);

  const done = () => {
    recoveryKey.fill(0);
    onDone();
  };

  return (
    <PanelCard title="Save your recovery key" description="Shown once. It opens the vault if you forget your passphrase.">
      <div data-part="vault-recovery-key" className="flex flex-col gap-md">
        <code className="rounded-md bg-fill-soft p-md font-mono text-code-small break-all text-fg select-all">{text}</code>
        <Checkbox label="I stored this key somewhere safe" checked={saved} onCheckedChange={setSaved} />
        <Button variant="primary" disabled={!saved} onClick={done}>
          Continue
        </Button>
      </div>
    </PanelCard>
  );
}
