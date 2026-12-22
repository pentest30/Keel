// The frame of every screen: the sidebar (dossier switcher and sections), the header
// (breadcrumb, command palette, theme) and the screen itself.
import { ChevronsUpDown, Folder, History, Monitor, Moon, Play, Sun } from "lucide-react";
import { Fragment, type ReactElement, useState } from "react";
import { Link, Outlet, useLocation, useMatch, useNavigate, useParams } from "react-router";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { useBundleImport } from "@/components/bundle-import";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Separator } from "@/components/ui/separator";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
  SidebarRail,
  SidebarTrigger,
} from "@/components/ui/sidebar";
import { useDossier, useDossiers } from "@/lib/api";
import { en } from "@/messages/en";
import { problemText } from "@/messages/problem";
import { runsText } from "@/messages/runs";
import { useRun, useRuns } from "@/runs/api";
import { DraftsProvider } from "@/runs/drafts";
import { CANDIDATE_ROUTE, NEW_RUN, RUN_NAV, classicPath, runPath, runViewPath } from "@/runs/paths";
import { CommandPalette } from "./command-palette";
import { REPORT_PARAM, withReport } from "./current";
import { CEX_ROUTE, NAV } from "./nav";
import { THEMES, type Theme, useTheme } from "./theme";

const THEME_ICONS: Readonly<Record<Theme, typeof Sun>> = {
  light: Sun,
  dark: Moon,
  system: Monitor,
};
const THEME_LABELS: Readonly<Record<Theme, string>> = {
  light: en.app.light,
  dark: en.app.dark,
  system: en.app.system,
};

/** The latest runs the switcher offers; the first screen lists them all. */
const RECENT_RUNS = 10;

interface Opened {
  readonly title: string;
  readonly where: string;
  readonly Icon: typeof Folder;
}

/** What is open: a dossier, a run, or neither. */
function useOpened(): Opened {
  const { dossier: dossierId, run: runId } = useParams();
  const dossier = useDossier(dossierId).data;
  const run = useRun(runId).data;
  if (dossier) {
    const where = [
      dossier.codebase,
      dossier.sources?.commit && en.dossiers.revision(dossier.sources.commit),
    ];
    return { title: dossier.title, where: where.filter(Boolean).join(" "), Icon: Folder };
  }
  if (runId) return { title: runId, where: run?.request.problem.name ?? "", Icon: Play };
  return { title: en.dossiers.pick, where: en.app.home, Icon: Folder };
}

function Switcher(): ReactElement {
  const list = useDossiers();
  const runs = useRuns();
  const { title, where, Icon } = useOpened();
  const navigate = useNavigate();
  const bundle = useBundleImport();
  return (
    <SidebarMenu>
      <SidebarMenuItem>
        {bundle.parts}
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <SidebarMenuButton size="lg">
              <span className="flex aspect-square size-8 items-center justify-center rounded-lg bg-sidebar-primary text-sidebar-primary-foreground">
                <Icon aria-hidden="true" className="size-4" />
              </span>
              <span className="grid flex-1 text-left text-sm leading-tight">
                <span className="sr-only">{en.dossiers.switch}: </span>
                <span className="truncate font-semibold">{title}</span>
                <span className="truncate text-xs">{where}</span>
              </span>
              <ChevronsUpDown aria-hidden="true" className="ml-auto size-4" />
            </SidebarMenuButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="min-w-64">
            {list.data?.dossiers.length ? (
              <DropdownMenuLabel>{en.dossiers.title}</DropdownMenuLabel>
            ) : null}
            {(list.data?.dossiers ?? []).map((d) => (
              <DropdownMenuItem
                key={d.id}
                disabled={Boolean(d.error)}
                onSelect={() => navigate(`/d/${encodeURIComponent(d.id)}/matrix`)}
              >
                <span className="truncate">{d.title ?? d.id}</span>
              </DropdownMenuItem>
            ))}
            {runs.data?.length ? <DropdownMenuLabel>{runsText.title}</DropdownMenuLabel> : null}
            {(runs.data ?? []).slice(0, RECENT_RUNS).map((r) => (
              <DropdownMenuItem key={r.id} onSelect={() => navigate(runPath(r.id))}>
                <span className="font-mono">{r.id}</span>
                <span className="max-w-64 truncate text-muted-foreground">{r.name}</span>
              </DropdownMenuItem>
            ))}
            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={() => navigate("/")}>{en.app.home}</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => navigate(NEW_RUN)}>
              {problemText.new}
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={bundle.choose} disabled={bundle.pending}>
              {problemText.import}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

/** The views of a run. Those of the previous interface are plain links to its pages. */
function RunSections({ run }: { readonly run: string }): ReactElement {
  const { pathname } = useLocation();
  return (
    <SidebarGroup>
      <SidebarGroupLabel>{runsText.run}</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          {RUN_NAV.map(({ view, label, Icon, here }) => {
            const to = runViewPath(run, view);
            const active = here && pathname.startsWith(to);
            return (
              <SidebarMenuItem key={view}>
                <SidebarMenuButton asChild isActive={active} tooltip={label}>
                  {here ? (
                    <Link to={to} aria-current={active ? "page" : undefined}>
                      <Icon aria-hidden="true" />
                      <span>{label}</span>
                    </Link>
                  ) : (
                    <a href={classicPath(run, view)}>
                      <Icon aria-hidden="true" />
                      <span>{label}</span>
                      <span className="sr-only"> ({runsText.sections.previous})</span>
                      <History aria-hidden="true" className="ml-auto opacity-60" />
                    </a>
                  )}
                </SidebarMenuButton>
              </SidebarMenuItem>
            );
          })}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}

function AppSidebar(): ReactElement {
  const { dossier, run } = useParams();
  const { pathname, search } = useLocation();
  const report = new URLSearchParams(search).get(REPORT_PARAM);
  const sections = [...new Set(NAV.map((n) => n.section))];
  return (
    <Sidebar collapsible="icon">
      <SidebarHeader>
        <Switcher />
      </SidebarHeader>
      <SidebarContent>
        <nav aria-label={en.app.screens} className="contents">
          {run ? <RunSections run={run} /> : null}
          {dossier
            ? sections.map((section) => (
                <SidebarGroup key={section}>
                  <SidebarGroupLabel>{en.sections[section]}</SidebarGroupLabel>
                  <SidebarGroupContent>
                    <SidebarMenu>
                      {NAV.filter((n) => n.section === section).map((n) => {
                        const base = `/d/${encodeURIComponent(dossier)}/${n.path}`;
                        const to = report
                          ? `${base}?${REPORT_PARAM}=${encodeURIComponent(report)}`
                          : base;
                        const active = pathname.startsWith(base);
                        return (
                          <SidebarMenuItem key={n.path}>
                            <SidebarMenuButton asChild isActive={active} tooltip={n.label}>
                              <Link to={to} aria-current={active ? "page" : undefined}>
                                <n.Icon aria-hidden="true" />
                                <span>{n.label}</span>
                              </Link>
                            </SidebarMenuButton>
                          </SidebarMenuItem>
                        );
                      })}
                    </SidebarMenu>
                  </SidebarGroupContent>
                </SidebarGroup>
              ))
            : null}
        </nav>
      </SidebarContent>
      <SidebarFooter>
        <SidebarMenu>
          <SidebarMenuItem>
            {/* Another page, not a route of this interface: a plain link. */}
            <SidebarMenuButton asChild>
              <a href="/classic/">
                <History aria-hidden="true" />
                <span>{en.app.classic}</span>
              </a>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarFooter>
      <SidebarRail />
    </Sidebar>
  );
}

/** What the breadcrumb shows after the dossier: set by each screen's route. */
export interface Crumb {
  readonly label: string;
  readonly to?: string;
}

function Crumbs({ trail }: { readonly trail: readonly Crumb[] }): ReactElement {
  return (
    <Breadcrumb>
      <BreadcrumbList>
        {trail.map((c, i) => (
          <Fragment key={`${i}-${c.label}`}>
            {i ? <BreadcrumbSeparator /> : null}
            <BreadcrumbItem>
              {c.to && i < trail.length - 1 ? (
                <BreadcrumbLink asChild>
                  <Link to={c.to}>{c.label}</Link>
                </BreadcrumbLink>
              ) : (
                <BreadcrumbPage>{c.label}</BreadcrumbPage>
              )}
            </BreadcrumbItem>
          </Fragment>
        ))}
      </BreadcrumbList>
    </Breadcrumb>
  );
}

function ThemeMenu(): ReactElement {
  const { theme, setTheme } = useTheme();
  const Icon = THEME_ICONS[theme];
  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon" aria-label={`${en.app.theme}: ${THEME_LABELS[theme]}`}>
          <Icon aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuLabel>{en.app.theme}</DropdownMenuLabel>
        <DropdownMenuRadioGroup
          value={theme}
          onValueChange={(v) => setTheme(THEMES.find((t) => t === v) ?? "system")}
        >
          {THEMES.map((t) => (
            <DropdownMenuRadioItem key={t} value={t}>
              {THEME_LABELS[t]}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** The breadcrumb of a run's screens. */
function useRunTrail(): Crumb[] {
  const { run } = useParams();
  const { pathname } = useLocation();
  const candidate = useMatch(CANDIDATE_ROUTE)?.params.candidate;
  if (pathname === NEW_RUN) return [{ label: problemText.new }];
  if (!run) return [];
  const view = RUN_NAV.find((n) => pathname.startsWith(runViewPath(run, n.view)));
  return [
    { label: run, to: runPath(run) },
    ...(view ? [{ label: view.label, to: runViewPath(run, view.view) }] : []),
    ...(candidate ? [{ label: candidate }] : []),
  ];
}

function useTrail(): Crumb[] {
  const { dossier: id } = useParams();
  const runTrail = useRunTrail();
  const dossier = useDossier(id);
  const { pathname, search } = useLocation();
  const cex = useMatch(CEX_ROUTE);
  const report = new URLSearchParams(search).get(REPORT_PARAM) ?? undefined;
  const keep = (to: string): string => withReport(to, report, dossier.data?.latest?.id);
  const trail: Crumb[] = [{ label: en.app.home, to: "/" }];
  if (!id) return [...trail, ...runTrail];
  const base = `/d/${encodeURIComponent(id)}`;
  const screen = NAV.find((n) => pathname.startsWith(`${base}/${n.path}`));
  const cell = cex ? [{ label: `${cex.params.design ?? ""} · ${cex.params.scenario ?? ""}` }] : [];
  return [
    ...trail,
    { label: dossier.data?.title ?? id, to: keep(`${base}/matrix`) },
    ...(screen ? [{ label: screen.label, to: keep(`${base}/${screen.path}`) }] : []),
    ...cell,
  ];
}

export function Shell(): ReactElement {
  const trail = useTrail();
  const [paletteOpen, setPaletteOpen] = useState(false);
  return (
    <SidebarProvider>
      <a
        href="#content"
        className="sr-only z-50 rounded-md bg-background px-3 py-2 focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        {en.app.skip}
      </a>
      <AppSidebar />
      <SidebarInset className="min-w-0">
        <header className="flex h-14 shrink-0 items-center gap-2 border-b px-4">
          <SidebarTrigger className="-ml-1" aria-label={en.app.toggleSidebar} />
          <Separator orientation="vertical" className="mr-2 data-[orientation=vertical]:h-4" />
          <Crumbs trail={trail} />
          <div className="ml-auto flex items-center gap-2">
            <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} />
            <ThemeMenu />
          </div>
        </header>
        <main id="content" tabIndex={-1} className="min-w-0 flex-1 p-4 outline-none md:p-6">
          <DraftsProvider>
            <Outlet />
          </DraftsProvider>
        </main>
      </SidebarInset>
    </SidebarProvider>
  );
}
