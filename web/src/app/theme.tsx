// Light and dark themes (shadcn's `dark` class on <html>), kept in local storage.
import {
  createContext,
  type ReactElement,
  type ReactNode,
  useContext,
  useEffect,
  useState,
} from "react";

export const THEMES = ["light", "dark", "system"] as const;
export type Theme = (typeof THEMES)[number];

const STORAGE_KEY = "keel-theme";
const DARK_QUERY = "(prefers-color-scheme: dark)";
const DARK_CLASS = "dark";

function stored(): Theme {
  const v = globalThis.localStorage?.getItem(STORAGE_KEY);
  return THEMES.find((t) => t === v) ?? "system";
}

function isDark(theme: Theme): boolean {
  if (theme === "system") return globalThis.matchMedia?.(DARK_QUERY).matches ?? false;
  return theme === DARK_CLASS;
}

/** Applies a theme to the document: called once before the first render too. */
export function applyTheme(theme: Theme = stored()): void {
  document.documentElement.classList.toggle(DARK_CLASS, isDark(theme));
}

interface ThemeState {
  readonly theme: Theme;
  readonly setTheme: (t: Theme) => void;
}

const ThemeContext = createContext<ThemeState>({ theme: "system", setTheme: () => undefined });

export function ThemeProvider({ children }: { readonly children: ReactNode }): ReactElement {
  const [theme, setThemeState] = useState<Theme>(stored);
  useEffect(() => {
    applyTheme(theme);
    if (theme !== "system") return undefined;
    const media = globalThis.matchMedia?.(DARK_QUERY);
    const follow = (): void => applyTheme("system");
    media?.addEventListener("change", follow);
    return () => media?.removeEventListener("change", follow);
  }, [theme]);
  const setTheme = (t: Theme): void => {
    globalThis.localStorage?.setItem(STORAGE_KEY, t);
    setThemeState(t);
  };
  return <ThemeContext.Provider value={{ theme, setTheme }}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeState {
  return useContext(ThemeContext);
}
