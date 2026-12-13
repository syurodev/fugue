// Run All hit an error (FUG-293): continue with the rest, or stop. The server's message is untrusted text and shows as text only.

import { Button, Dialog, ServerText } from "../../../../kit";
import type { StopPrompt } from "./SqlFileRunner";

export function StopDialog({ prompt, onAnswer }: { readonly prompt: StopPrompt | null; readonly onAnswer: (go: boolean) => void }) {
  return (
    <Dialog
      open={prompt !== null}
      onOpenChange={(open) => {
        if (!open) onAnswer(false);
      }}
      variant="confirm"
      title="A statement failed"
      description={
        prompt
          ? `${prompt.remaining} more ${prompt.remaining === 1 ? "statement is" : "statements are"} left in the file. Continue with them, or stop here?`
          : undefined
      }
      footer={
        <>
          <Button variant="secondary" onClick={() => onAnswer(false)} data-part="run-all-stop">
            Stop
          </Button>
          <Button variant="primary" onClick={() => onAnswer(true)} data-part="run-all-continue">
            Continue
          </Button>
        </>
      }
    >
      {prompt && prompt.message !== "" ? (
        <p data-part="run-all-error" className="m-0 text-body text-tone-danger-fg">
          <ServerText text={prompt.message} mono max={600} />
        </p>
      ) : null}
    </Dialog>
  );
}
