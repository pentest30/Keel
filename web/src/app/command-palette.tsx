// The command palette (Ctrl K or ⌘K): go to a screen, a design or a failing cell.
import { Search } from "lucide-react";
import { type ReactElement, useEffect } from "react";
import { useNavigate } from "react-router";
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
import { useCurrent } from "./current";
import { NAV, cexPath } from "./nav";

const OPEN_KEY = "k";

export function CommandPalette({
  open,
  onOpenChange,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
}): ReactElement {
  const navigate = useNavigate();
  const { dossierId, index } = useCurrent();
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
            {base
              ? NAV.map((n) => (
                  <CommandItem key={n.path} onSelect={() => go(`${base}/${n.path}`)}>
                    <n.Icon aria-hidden="true" />
                    {n.label}
                  </CommandItem>
                ))
              : null}
          </CommandGroup>
          {base && index ? (
            <CommandGroup heading={en.command.designs}>
              {index.report.designs.map((d) => (
                <CommandItem
                  key={d.code}
                  value={`design ${d.code}`}
                  onSelect={() => go(`${base}/matrix?focus=${encodeURIComponent(d.code)}`)}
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
                  onSelect={() => go(cexPath(dossierId, v.design, v.scenario))}
                >
                  <VerdictIcon kind="fails" />
                  {v.design} · {v.scenario}
                </CommandItem>
              ))}
            </CommandGroup>
          ) : null}
        </CommandList>
      </CommandDialog>
    </>
  );
}
