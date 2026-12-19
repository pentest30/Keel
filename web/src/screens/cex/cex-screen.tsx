// Screen 2, the counterexample in sequence (milestone U2).
import type { ReactElement } from "react";
import { useParams } from "react-router";
import { en } from "@/messages/en";

export function CexScreen(): ReactElement {
  const { design, scenario } = useParams();
  return (
    <div className="space-y-2">
      <h1 className="text-2xl font-semibold tracking-tight">
        {en.cex.title}: {design} · {scenario}
      </h1>
      <p className="text-muted-foreground">{en.cex.soon}</p>
    </div>
  );
}
