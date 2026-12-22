// The import of a bundle, from the first screen and from the sidebar's switcher.
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { problemText as text } from "@/messages/problem";
import { type Answer, type App, contains, ok, renderApp } from "@/test/app";
import { recordedErrors, recordedPost, recordedRuns } from "@/test/runs";

// A seed past what a JavaScript number holds: Keel must get it as the file has it.
const BUNDLE = '{"schema":"keel.bundle/0.1","seed":18446744073709551615}';

interface Page extends App {
  readonly sent: readonly string[];
}

function page(path: string, answer: Answer): Page {
  const sent: string[] = [];
  const app = renderApp(path, (method, url, body) => {
    if (method !== "POST") return undefined;
    sent.push(`${url} ${body}`);
    return answer(method, url, body);
  });
  return { ...app, sent };
}

const imported: Answer = () => ok(recordedRuns().find((r) => r.id === "run-00008"));
const file = (): File => new File([BUNDLE], "bundle.json", { type: "application/json" });

describe("the import of a bundle", () => {
  it("sends the file as it is, and opens the run that reproduces it", async () => {
    const user = userEvent.setup();
    const app = page("/", imported);
    expect(await screen.findByRole("button", { name: text.import })).toBeInTheDocument();
    const [input] = screen.getAllByLabelText(text.importFile);
    await user.upload(input as HTMLInputElement, file()); // the label names a file input
    await waitFor(() => expect(app.path()).toBe("/r/run-00008/candidates"));
    expect(app.sent).toEqual([`/runs/import ${BUNDLE}`]);
  });

  it("says why Keel refuses a bundle, and takes another one", async () => {
    const user = userEvent.setup();
    const app = page("/", () => recordedPost("an edited bundle"));
    await screen.findByRole("button", { name: text.import });
    const [input] = screen.getAllByLabelText(text.importFile);
    await user.upload(input as HTMLInputElement, file()); // the label names a file input
    const dialog = await screen.findByRole("alertdialog", { name: text.importRefused });
    recordedErrors("an edited bundle").forEach((e) => expect(dialog).toHaveTextContent(e));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    await user.upload(input as HTMLInputElement, file()); // the same file, chosen again
    expect(app.sent).toEqual([app.sent[0], app.sent[0]]);
  });

  it("is offered with a new run in the switcher", async () => {
    const user = userEvent.setup();
    const app = page("/d/presence-1/matrix", imported);
    const chosen = vi.spyOn(HTMLInputElement.prototype, "click");
    await user.click(await screen.findByRole("button", { name: contains("Switch") }));
    await user.click(await screen.findByRole("menuitem", { name: text.import }));
    expect(chosen.mock.contexts).toEqual([screen.getByLabelText(text.importFile)]);
    await user.click(screen.getByRole("button", { name: contains("Switch") }));
    await user.click(await screen.findByRole("menuitem", { name: text.new }));
    expect(app.path()).toBe("/r/new");
  });
});
