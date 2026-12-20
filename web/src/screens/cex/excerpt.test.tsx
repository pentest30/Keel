// A citation's excerpt as `keel serve` gives it: its code when its lines were read, and
// why not when the citation could not be checked (◌), the route answering 200 then.
import { render, screen } from "@testing-library/react";
import type { Excerpt } from "@/lib/api";
import { fakeExcerpt, fixtureReport } from "@/test/app";
import { ExcerptBody } from "./excerpt";

const CITED = "step.close.read/0";
const REASON = "no clone of repository 'demo-transport' is given";

function found(): Excerpt {
  const excerpt = fakeExcerpt(fixtureReport("presence-1"), CITED);
  if (!excerpt) throw new Error(`no citation ${CITED} in the fixture`);
  return excerpt;
}

function unreadable(): Excerpt {
  const excerpt = found();
  return {
    ...excerpt,
    repository: null,
    revision: null,
    path: null,
    first: null,
    lines: [],
    highlight: null,
    state: "unreadable",
    check: { ...excerpt.check, state: "unreadable", detail: REASON },
  };
}

describe("an excerpt", () => {
  it("shows the cited lines of a citation found in them", () => {
    render(<ExcerptBody excerpt={found()} />);
    expect(screen.getByText("Found at its line")).toBeInTheDocument();
    const code = screen.getByRole("region");
    expect(code.ariaLabel?.startsWith("Code of src/hub.ts")).toBe(true);
  });

  it("says why a citation could not be checked, and shows no code", () => {
    render(<ExcerptBody excerpt={unreadable()} />);
    expect(screen.getByText("Could not be checked")).toBeInTheDocument();
    expect(screen.getByText(REASON)).toBeInTheDocument();
    expect(screen.queryByRole("region")).toBeNull();
  });
});
