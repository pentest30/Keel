import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { setNonce } from "get-nonce";
import { createBrowserRouter, RouterProvider } from "react-router";
import { TooltipProvider } from "@/components/ui/tooltip";
import { routes } from "./app/routes";
import { applyTheme, ThemeProvider } from "./app/theme";
import "./index.css";

/** Queries fail fast: the server is local, a failure is not a flaky network. */
const RETRIES = 1;

/** The page's nonce, when `keel serve` wrote one: the style elements the dialogs add carry
 * it, so that the Content-Security-Policy allows them. */
const nonce = document.querySelector<HTMLMetaElement>('meta[name="keel-csp-nonce"]')?.content;
if (nonce && !nonce.startsWith("__")) setNonce(nonce);

applyTheme();
const queryClient = new QueryClient({
  defaultOptions: { queries: { retry: RETRIES, refetchOnWindowFocus: false } },
});
const router = createBrowserRouter(routes);
const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root");

createRoot(root).render(
  <StrictMode>
    <ThemeProvider>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider delayDuration={300}>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ThemeProvider>
  </StrictMode>,
);
