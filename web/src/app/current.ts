// The dossier and report a screen shows: the dossier from the route, the report from
// `?report=`, or the dossier's latest.
import { useMemo } from "react";
import { useParams, useSearchParams } from "react-router";
import { type DossierDetail, useDossier, useReport } from "@/lib/api";
import { indexReport, type ReportIndex } from "@/report/model";

export const REPORT_PARAM = "report";

export interface Current {
  readonly dossierId: string | undefined;
  readonly dossier: DossierDetail | undefined;
  readonly reportId: string | undefined;
  readonly index: ReportIndex | undefined;
  readonly loading: boolean;
  readonly error: Error | null;
  readonly retry: () => void;
}

export function useCurrent(): Current {
  const { dossier: dossierId } = useParams();
  const [params] = useSearchParams();
  const dossier = useDossier(dossierId);
  const reportId = params.get(REPORT_PARAM) ?? dossier.data?.latest?.id ?? undefined;
  const report = useReport(dossierId, reportId);
  const index = useMemo(() => (report.data ? indexReport(report.data) : undefined), [report.data]);
  return {
    dossierId,
    dossier: dossier.data,
    reportId,
    index,
    loading: dossier.isPending || (reportId !== undefined && report.isPending),
    error: dossier.error ?? report.error,
    retry: () => {
      void dossier.refetch();
      void report.refetch();
    },
  };
}

/** Adds `report=` to a path when the report shown is not the dossier's latest. */
export function withReport(
  path: string,
  report: string | undefined,
  latest: string | undefined,
): string {
  if (!report || report === latest) return path;
  const sep = path.includes("?") ? "&" : "?";
  return `${path}${sep}${REPORT_PARAM}=${encodeURIComponent(report)}`;
}

/** A path inside the current dossier, keeping the chosen report. */
export function dossierPath(
  dossierId: string,
  rest: string,
  reportId: string | undefined,
  latest: string | undefined,
): string {
  const base = `/d/${encodeURIComponent(dossierId)}/${rest}`;
  return reportId && reportId !== latest
    ? `${base}?${REPORT_PARAM}=${encodeURIComponent(reportId)}`
    : base;
}
