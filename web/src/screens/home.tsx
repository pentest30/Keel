// The first screen: the dossiers and the runs. Without dossiers, the runs come first, and a
// line says how to serve some.
import { Folder } from "lucide-react";
import type { ReactElement } from "react";
import { Link } from "react-router";
import { useBundleImport } from "@/components/bundle-import";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { type DossierItem, useDossiers } from "@/lib/api";
import { en } from "@/messages/en";
import { problemText } from "@/messages/problem";
import { runsText } from "@/messages/runs";
import { useRuns } from "@/runs/api";
import { NEW_RUN } from "@/runs/paths";
import { RunTable } from "./run-table";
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

function DossiersContent(): ReactElement {
  const q = useDossiers();
  if (q.isPending) return <Loading />;
  if (q.error) {
    return (
      <Failed
        what={en.dossiers.title}
        error={q.error}
        retry={() => void q.refetch()}
        heading="h3"
      />
    );
  }
  const { configured, dossiers } = q.data;
  if (!configured) return <p className="text-muted-foreground">{en.dossiers.notConfigured}</p>;
  if (!dossiers.length) return <p className="text-muted-foreground">{en.dossiers.empty}</p>;
  return (
    <ul className="grid gap-4 sm:grid-cols-2">
      {dossiers.map((d) => (
        <li key={d.id} className="relative">
          <DossierCard d={d} />
        </li>
      ))}
    </ul>
  );
}

function RunsContent(): ReactElement {
  const q = useRuns();
  if (q.isPending) return <Loading />;
  if (q.error) {
    return (
      <Failed what={runsText.title} error={q.error} retry={() => void q.refetch()} heading="h3" />
    );
  }
  if (!q.data.length) return <p className="text-muted-foreground">{runsText.none}</p>;
  return <RunTable runs={q.data} />;
}

function Dossiers(): ReactElement {
  return (
    <section aria-labelledby="dossiers-title" className="space-y-4">
      <h2 id="dossiers-title" className="text-xl font-semibold tracking-tight">
        {en.dossiers.title}
      </h2>
      <DossiersContent />
    </section>
  );
}

function Runs(): ReactElement {
  const bundle = useBundleImport();
  return (
    <section aria-labelledby="runs-title" className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <h2 id="runs-title" className="text-xl font-semibold tracking-tight">
            {runsText.title}
          </h2>
          <p className="text-sm text-muted-foreground">{runsText.intro}</p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button asChild size="sm">
            <Link to={NEW_RUN}>{problemText.new}</Link>
          </Button>
          <Button variant="outline" size="sm" onClick={bundle.choose} disabled={bundle.pending}>
            {bundle.pending ? problemText.importing : problemText.import}
          </Button>
          {bundle.parts}
        </div>
      </div>
      <RunsContent />
    </section>
  );
}

export function HomeScreen(): ReactElement {
  const dossiers = useDossiers();
  const runsFirst = dossiers.data?.configured === false;
  return (
    <div className="mx-auto max-w-6xl space-y-8">
      <h1 className="text-2xl font-semibold tracking-tight">{en.app.name}</h1>
      {runsFirst ? (
        <>
          <Runs />
          <Dossiers />
        </>
      ) : (
        <>
          <Dossiers />
          <Runs />
        </>
      )}
    </div>
  );
}
