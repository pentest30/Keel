// The screens and their URLs (section 6): each can be copied and opened directly.
import type { RouteObject } from "react-router";
import { Navigate, useParams } from "react-router";
import type { ReactElement } from "react";
import { CexList } from "@/screens/cex/cex-list";
import { CexScreen } from "@/screens/cex/cex-screen";
import { HomeScreen } from "@/screens/home";
import { HypothesesScreen } from "@/screens/hypotheses/hypotheses-screen";
import { MatrixScreen } from "@/screens/matrix/matrix-screen";
import { NotFound } from "@/screens/status";
import { Shell } from "./shell";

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
      { path: "*", element: <NotFound /> },
    ],
  },
];
