// The frame of every screen: the sidebar (dossier switcher and sections), the header
// (breadcrumb, command palette, theme) and the screen itself.
import { ChevronsUpDown, Folder, History, Monitor, Moon, Sun } from "lucide-react";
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

function DossierSwitcher(): ReactElement {
  const { dossier: id } = useParams();
  const list = useDossiers();
  const current = useDossier(id);
  const navigate = useNavigate();
  const title = current.data?.title ?? en.dossiers.pick;
  const where = current.data
    ? [
        current.data.codebase,
        current.data.sources?.commit && en.dossiers.revision(current.data.sources.commit),
      ]
        .filter(Boolean)
        .join(" ")
    : en.app.home;
  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <SidebarMenuButton size="lg">
              <span className="flex aspect-square size-8 items-center justify-center rounded-lg bg-sidebar-primary text-sidebar-primary-foreground">
                <Folder aria-hidden="true" className="size-4" />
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
            <DropdownMenuLabel>{en.dossiers.title}</DropdownMenuLabel>
            {(list.data?.dossiers ?? []).map((d) => (
              <DropdownMenuItem
                key={d.id}
                disabled={Boolean(d.error)}
                onSelect={() => navigate(`/d/${encodeURIComponent(d.id)}/matrix`)}
              >
                <span className="truncate">{d.title ?? d.id}</span>
              </DropdownMenuItem>
            ))}
            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={() => navigate("/")}>{en.app.home}</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

function AppSidebar(): ReactElement {
  const { dossier } = useParams();
  const { pathname, search } = useLocation();
  const report = new URLSearchParams(search).get(REPORT_PARAM);
  const sections = [...new Set(NAV.map((n) => n.section))];
  return (
    <Sidebar collapsible="icon">
      <SidebarHeader>
        <DossierSwitcher />
      </SidebarHeader>
      <SidebarContent>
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

function useTrail(): Crumb[] {
  const { dossier: id } = useParams();
  const dossier = useDossier(id);
  const { pathname, search } = useLocation();
  const cex = useMatch(CEX_ROUTE);
  const report = new URLSearchParams(search).get(REPORT_PARAM) ?? undefined;
  const keep = (to: string): string => withReport(to, report, dossier.data?.latest?.id);
  const trail: Crumb[] = [{ label: en.app.home, to: "/" }];
  if (!id) return trail;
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
          <Outlet />
        </main>
      </SidebarInset>
    </SidebarProvider>
  );
}
