// The list of dossiers: the first screen, and the way to choose one.
import { Folder } from "lucide-react";
import type { ReactElement } from "react";
import { Link } from "react-router";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { type DossierItem, useDossiers } from "@/lib/api";
import { en } from "@/messages/en";
import { Failed, Loading } from "./status";

function DossierCard({ d }: { readonly d: DossierItem }): ReactElement {
  if (d.error) {
    return (
      <Card>
        <CardHeader>
          <CardTitle>{d.id}</CardTitle>
          <CardDescription>
            {en.dossiers.invalid}: {d.error}
          </CardDescription>
        </CardHeader>
      </Card>
    );
  }
  const where = [d.codebase, d.revision && en.dossiers.revision(d.revision)]
    .filter(Boolean)
    .join(" ");
  return (
    <Card className="transition-colors focus-within:ring-2 focus-within:ring-ring hover:bg-accent/50">
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <Folder aria-hidden="true" className="size-4" />
          <Link
            to={`/d/${encodeURIComponent(d.id)}/matrix`}
            className="after:absolute after:inset-0 focus-visible:outline-none"
          >
            {d.title ?? d.id}
          </Link>
        </CardTitle>
        <CardDescription className="space-y-0.5">
          {where ? <span className="block">{where}</span> : null}
          <span className="block">
            {en.dossiers.reports(d.reports ?? 0)}
            {d.latest ? ` · ${en.dossiers.latest}: ${d.latest.id}, ${d.latest.created_at}` : ""}
          </span>
        </CardDescription>
      </CardHeader>
    </Card>
  );
}

export function HomeScreen(): ReactElement {
  const q = useDossiers();
  if (q.isPending) return <Loading />;
  if (q.error)
    return <Failed what={en.dossiers.title} error={q.error} retry={() => void q.refetch()} />;
  const { configured, dossiers } = q.data;
  return (
    <div className="mx-auto max-w-4xl space-y-4">
      <h1 className="text-2xl font-semibold tracking-tight">{en.dossiers.title}</h1>
      {!configured ? <p className="text-muted-foreground">{en.dossiers.notConfigured}</p> : null}
      {configured && !dossiers.length ? (
        <p className="text-muted-foreground">{en.dossiers.empty}</p>
      ) : null}
      <ul className="grid gap-4 sm:grid-cols-2">
        {dossiers.map((d) => (
          <li key={d.id} className="relative">
            <DossierCard d={d} />
          </li>
        ))}
      </ul>
    </div>
  );
}
