// The screens and their URLs (section 6): each can be copied and opened directly.
import type { RouteObject } from "react-router";
import { Navigate, useParams } from "react-router";
import { lazy, type ReactElement, Suspense } from "react";
import { CexList } from "@/screens/cex/cex-list";
import { CexScreen } from "@/screens/cex/cex-screen";
import { HomeScreen } from "@/screens/home";
import { HypothesesScreen } from "@/screens/hypotheses/hypotheses-screen";
import { MatrixScreen } from "@/screens/matrix/matrix-screen";
import { Loading, NotFound } from "@/screens/status";
import { Shell } from "./shell";

/** The screens of a run load when one opens: a dossier's reader does not fetch them. */
const RunLayout = lazy(async () => ({ default: (await import("@/screens/runs")).RunLayout }));
const Candidates = lazy(async () => ({
  default: (await import("@/screens/runs")).CandidatesScreen,
}));
const Candidate = lazy(async () => ({ default: (await import("@/screens/runs")).CandidateScreen }));
const NewRun = lazy(async () => ({ default: (await import("@/screens/runs")).NewRunScreen }));
const RunProblem = lazy(async () => ({
  default: (await import("@/screens/runs")).RunProblemScreen,
}));
const Simulation = lazy(async () => ({
  default: (await import("@/screens/runs")).SimulationScreen,
}));
const Decision = lazy(async () => ({ default: (await import("@/screens/runs")).DecisionScreen }));

function ToMatrix(): ReactElement {
  const { dossier } = useParams();
  return <Navigate replace to={`/d/${encodeURIComponent(dossier ?? "")}/matrix`} />;
}

export const routes: RouteObject[] = [
  {
    element: <Shell />,
    children: [
      { index: true, element: <HomeScreen /> },
      { path: "d/:dossier", element: <ToMatrix /> },
      { path: "d/:dossier/matrix", element: <MatrixScreen /> },
      { path: "d/:dossier/cex", element: <CexList /> },
      { path: "d/:dossier/cex/:design/:scenario", element: <CexScreen /> },
      { path: "d/:dossier/hypotheses", element: <HypothesesScreen /> },
      {
        path: "r/new",
        element: (
          <Suspense fallback={<Loading />}>
            <NewRun />
          </Suspense>
        ),
      },
      {
        path: "r/:run",
        element: (
          <Suspense fallback={<Loading />}>
            <RunLayout />
          </Suspense>
        ),
        children: [
          { index: true, element: <Navigate replace to="candidates" /> },
          { path: "problem", element: <RunProblem /> },
          { path: "candidates", element: <Candidates /> },
          { path: "candidates/:candidate", element: <Candidate /> },
          { path: "simulation", element: <Simulation /> },
          { path: "decision", element: <Decision /> },
          { path: "*", element: <NotFound /> },
        ],
      },
      { path: "*", element: <NotFound /> },
    ],
  },
];
