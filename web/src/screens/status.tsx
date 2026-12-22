// What a screen shows while its data loads, when it cannot, and for an unknown address.
import type { ReactElement } from "react";
import { Link } from "react-router";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { en } from "@/messages/en";

export function Loading(): ReactElement {
  return (
    <div role="status" aria-live="polite" className="space-y-3">
      <span className="sr-only">{en.app.loading}</span>
      <Skeleton className="h-8 w-64" />
      <Skeleton className="h-24 w-full" />
      <Skeleton className="h-64 w-full" />
    </div>
  );
}

export function Failed({
  what,
  error,
  retry,
  heading: Heading = "h1",
}: {
  readonly what: string;
  readonly error: Error;
  readonly retry?: () => void;
  /** The level of its heading, when it stands for a part of the screen. */
  readonly heading?: "h1" | "h3";
}): ReactElement {
  return (
    <div role="alert" className="space-y-3 rounded-lg border p-4">
      <Heading className="font-semibold">{en.app.error(what)}</Heading>
      <p className="text-sm text-muted-foreground">{error.message}</p>
      {retry ? (
        <Button variant="outline" size="sm" onClick={retry}>
          {en.app.retry}
        </Button>
      ) : null}
    </div>
  );
}

export function NotFound(): ReactElement {
  return (
    <div className="space-y-2">
      <h1 className="text-2xl font-semibold">{en.app.notFound}</h1>
      <p className="text-muted-foreground">{en.app.notFoundText}</p>
      <Link className="underline underline-offset-4" to="/">
        {en.app.home}
      </Link>
    </div>
  );
}
