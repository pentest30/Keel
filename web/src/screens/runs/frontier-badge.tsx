// Whether another design dominates one, as the engine compared them.
import type { ReactElement } from "react";
import { Badge } from "@/components/ui/badge";
import { simulationText as text } from "@/messages/simulation";

export function FrontierBadge({ frontier }: { readonly frontier: boolean }): ReactElement {
  return frontier ? (
    <Badge variant="outline" className="border-foreground font-semibold">
      {text.frontier}
    </Badge>
  ) : (
    <Badge variant="secondary">{text.dominated}</Badge>
  );
}
