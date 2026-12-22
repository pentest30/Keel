// The import of a bundle: a file field, opened by the button or the menu item that offers it,
// and why Keel refuses a bundle.
import { AlertDialog } from "radix-ui";
import { type ReactElement, useRef } from "react";
import { useNavigate } from "react-router";
import { Button } from "@/components/ui/button";
import { errorsOf } from "@/lib/http";
import { problemText as text } from "@/messages/problem";
import { useImportRun } from "@/runs/api";
import { runPath } from "@/runs/paths";

export interface BundleImport {
  /** Opens the choice of a file. */
  readonly choose: () => void;
  readonly pending: boolean;
  /** The file field and the refusal: to render where `choose` is offered. */
  readonly parts: ReactElement;
}

function Refusal({
  error,
  close,
}: {
  readonly error: Error;
  readonly close: () => void;
}): ReactElement {
  return (
    <AlertDialog.Root open onOpenChange={(open) => (open ? undefined : close())}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 bg-black/50" />
        <AlertDialog.Content className="fixed top-[50%] left-[50%] z-50 grid w-full max-w-[calc(100%-2rem)] translate-x-[-50%] translate-y-[-50%] gap-4 rounded-lg border bg-background p-6 shadow-lg outline-none sm:max-w-lg">
          <AlertDialog.Title className="text-lg leading-none font-semibold">
            {text.importRefused}
          </AlertDialog.Title>
          <AlertDialog.Description asChild>
            <ul className="list-disc space-y-1 pl-5 text-sm">
              {errorsOf(error).map((e) => (
                <li key={e}>{e}</li>
              ))}
            </ul>
          </AlertDialog.Description>
          <AlertDialog.Cancel asChild>
            <Button variant="outline" className="justify-self-end">
              {text.close}
            </Button>
          </AlertDialog.Cancel>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

export function useBundleImport(): BundleImport {
  const input = useRef<HTMLInputElement>(null);
  const navigate = useNavigate();
  const load = useImportRun();
  const send = (file: File | undefined): void => {
    if (!file) return;
    load.mutate(file, { onSuccess: (run) => void navigate(runPath(run.id)) });
  };
  return {
    choose: () => input.current?.click(),
    pending: load.isPending,
    parts: (
      <>
        <input
          ref={input}
          type="file"
          accept="application/json,.json"
          aria-label={text.importFile}
          hidden
          // Emptied first, so that the same file can be chosen again after a refusal.
          onClick={() => Object.assign(input.current ?? {}, { value: "" })}
          onChange={(e) => send(e.target.files?.[0])}
        />
        {load.error ? <Refusal error={load.error} close={load.reset} /> : null}
      </>
    ),
  };
}
