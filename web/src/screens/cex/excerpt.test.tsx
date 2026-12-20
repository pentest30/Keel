// A citation's excerpt as `keel serve` gives it: its code when its lines were read, and
// why not when the citation could not be checked (◌), the route answering 200 then. The
// two unreadable excerpts are those the server gives for the citations of
// presence-demo-faults.sources.json that name no line and no declared clone.
import { render, screen } from "@testing-library/react";
import type { CitationCheck, Excerpt } from "@/lib/api";
import { fakeExcerpt, fixtureReport } from "@/test/app";
import { ExcerptBody } from "./excerpt";

const CITED = "step.close.read/0";

function found(): Excerpt {
  const excerpt = fakeExcerpt(fixtureReport("presence-1"), CITED);
  if (!excerpt) throw new Error(`no citation ${CITED} in the fixture`);
  return excerpt;
}

const NOT_READ = {
  first: null,
  lines: [],
  highlight: null,
} as const;

function unreadable(check: CitationCheck, rest: Partial<Excerpt>): Excerpt {
  return {
    ...found(),
    repository: null,
    revision: null,
    path: null,
    language: null,
    quote: null,
    ...NOT_READ,
    ...rest,
    state: "unreadable",
    check,
  };
}

const DOCUMENT = unreadable(
  {
    id: "step.client.open/1",
    fact: "step.client.open",
    citation: "design review, November 2026",
    state: "unreadable",
    lines: [],
    detail: "the citation names no line",
  },
  {},
);

const UNDECLARED = unreadable(
  {
    id: "step.heartbeat.entry/1",
    fact: "step.heartbeat.entry",
    citation: "demo-transport@v3:src/socket.ts:5",
    state: "unreadable",
    lines: [],
    detail: "no clone of repository 'demo-transport' is given",
  },
  {
    repository: "demo-transport",
    revision: "v3",
    path: "src/socket.ts",
    language: "typescript",
    quote: "socket.send(frame);",
  },
);

describe("an excerpt", () => {
  it("shows the cited lines of a citation found in them", () => {
    render(<ExcerptBody excerpt={found()} />);
    expect(screen.getByText("Found at its line")).toBeInTheDocument();
    const code = screen.getByRole("region");
    expect(code.ariaLabel?.startsWith("Code of src/hub.ts")).toBe(true);
  });

  it("says why a citation that names no line could not be checked", () => {
    render(<ExcerptBody excerpt={DOCUMENT} />);
    expect(screen.getByText("Could not be checked")).toBeInTheDocument();
    expect(screen.getByText("the citation names no line")).toBeInTheDocument();
    expect(screen.queryByRole("region")).toBeNull();
  });

  it("says where a file that could not be read is, and why, with no code", () => {
    render(<ExcerptBody excerpt={UNDECLARED} />);
    expect(screen.getByText("Could not be checked")).toBeInTheDocument();
    expect(screen.getByText("demo-transport:src/socket.ts at v3")).toBeInTheDocument();
    expect(
      screen.getByText("no clone of repository 'demo-transport' is given"),
    ).toBeInTheDocument();
    expect(screen.queryByRole("region")).toBeNull();
  });
});
