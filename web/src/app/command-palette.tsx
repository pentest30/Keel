// The command palette (Ctrl K or ⌘K): go to a screen, a design, a failing cell or, on a
// counterexample, one of its steps.
import { Search } from "lucide-react";
import { type ReactElement, useEffect } from "react";
import { useMatch, useNavigate, useSearchParams } from "react-router";
import { VerdictIcon } from "@/components/symbols";
import { Button } from "@/components/ui/button";
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { en } from "@/messages/en";
import { cellKey, counterexampleOf, failingSet, type ReportIndex } from "@/report/model";
import type { ExportStep } from "@/report/types.gen";
import { problemText } from "@/messages/problem";
import { runsText } from "@/messages/runs";
import { useRuns } from "@/runs/api";
import { NEW_RUN, runPath } from "@/runs/paths";
import { useCurrent, withReport } from "./current";
import { CEX_ROUTE, NAV, SET_PARAM, STEP_PARAM, cexPath, matrixPath } from "./nav";

const OPEN_KEY = "k";

/** The steps of the counterexample a cex route shows, with the set it is under. */
function stepsShown(
  ix: ReportIndex | undefined,
  design: string | undefined,
  scenario: string | undefined,
  asked: string | null,
): { readonly set: string; readonly steps: readonly ExportStep[] } | undefined {
  if (!ix || !design || !scenario) return undefined;
  const cell = ix.cells.get(cellKey(design, scenario));
  const set = asked ?? (cell ? failingSet(cell, ix.reference)?.id : undefined);
  const cx = set ? counterexampleOf(ix, design, scenario, set) : undefined;
  return cx && set ? { set, steps: [...cx.export.steps, ...(cx.export.cycle ?? [])] } : undefined;
}

export function CommandPalette({
  open,
  onOpenChange,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
}): ReactElement {
  const navigate = useNavigate();
  const { dossierId, dossier, index, reportId } = useCurrent();
  const cex = useMatch(CEX_ROUTE);
  const [params] = useSearchParams();
  const runs = useRuns();
  const { design, scenario } = cex?.params ?? {};
  const shown = stepsShown(index, design, scenario, params.get(SET_PARAM));
  const latest = dossier?.latest?.id;
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key.toLowerCase() === OPEN_KEY && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        onOpenChange(!open);
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open, onOpenChange]);

  const go = (to: string): void => {
    onOpenChange(false);
    void navigate(to);
  };
  const base = dossierId ? `/d/${encodeURIComponent(dossierId)}` : undefined;
  const failing = index ? index.report.verdicts.filter((v) => v.verdict === "FAILS") : [];

  return (
    <>
      <Button
        variant="outline"
        size="sm"
        className="gap-2 text-muted-foreground"
        onClick={() => onOpenChange(true)}
        aria-keyshortcuts="Control+K Meta+K"
      >
        <Search aria-hidden="true" />
        <span>{en.command.open}</span>
        <kbd className="hidden rounded border bg-muted px-1.5 font-mono text-xs sm:inline">
          {en.command.shortcut}
        </kbd>
      </Button>
      <CommandDialog
        open={open}
        onOpenChange={onOpenChange}
        title={en.command.title}
        description={en.command.description}
      >
        <CommandInput placeholder={en.command.placeholder} aria-label={en.command.placeholder} />
        <CommandList>
          <CommandEmpty>{en.command.empty}</CommandEmpty>
          <CommandGroup heading={en.command.screens}>
            <CommandItem onSelect={() => go("/")}>{en.app.home}</CommandItem>
            <CommandItem onSelect={() => go(NEW_RUN)}>{problemText.new}</CommandItem>
            {base
              ? NAV.map((n) => (
                  <CommandItem
                    key={n.path}
                    onSelect={() => go(withReport(`${base}/${n.path}`, reportId, latest))}
                  >
                    <n.Icon aria-hidden="true" />
                    {n.label}
                  </CommandItem>
                ))
              : null}
          </CommandGroup>
          {runs.data?.length ? (
            <CommandGroup heading={runsText.title}>
              {runs.data.map((r) => (
                <CommandItem
                  key={r.id}
                  value={`run ${r.id} ${r.name}`}
                  onSelect={() => go(runPath(r.id))}
                >
                  <span className="font-mono">{r.id}</span>
                  <span className="truncate text-muted-foreground">{r.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          ) : null}
          {base && index ? (
            <CommandGroup heading={en.command.designs}>
              {index.report.designs.map((d) => (
                <CommandItem
                  key={d.code}
                  value={`design ${d.code}`}
                  onSelect={() =>
                    go(withReport(matrixPath(dossierId ?? "", d.code), reportId, latest))
                  }
                >
                  {d.code}
                </CommandItem>
              ))}
            </CommandGroup>
          ) : null}
          {dossierId && failing.length ? (
            <CommandGroup heading={en.command.cells}>
              {failing.map((v) => (
                <CommandItem
                  key={`${v.design} ${v.scenario}`}
                  value={`fails ${v.design} ${v.scenario}`}
                  onSelect={() =>
                    go(withReport(cexPath(dossierId, v.design, v.scenario), reportId, latest))
                  }
                >
                  <VerdictIcon kind="fails" />
                  {v.design} · {v.scenario}
                </CommandItem>
              ))}
            </CommandGroup>
          ) : null}
          {dossierId && design && scenario && shown ? (
            <CommandGroup heading={en.command.steps}>
              {shown.steps.map((s, i) => (
                <CommandItem
                  key={`step ${i + 1}`}
                  value={`step ${i + 1} ${s.actor} ${s.text}`}
                  onSelect={() =>
                    go(
                      withReport(
                        `${cexPath(dossierId, design, scenario, shown.set)}&${STEP_PARAM}=${i + 1}`,
                        reportId,
                        latest,
                      ),
                    )
                  }
                >
                  {i + 1}. {s.actor}: {s.text}
                </CommandItem>
              ))}
            </CommandGroup>
          ) : null}
        </CommandList>
      </CommandDialog>
    </>
  );
}
