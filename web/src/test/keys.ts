// Moving with the keyboard alone, as the tests of A3 do.
import type userEvent from "@testing-library/user-event";

/** At most this many presses of Tab to reach an element. */
const MAX_TABS = 80;

/** Presses Tab until the focus is on an element `found` accepts, and fails if it never is. */
export async function tabUntil(
  user: ReturnType<typeof userEvent.setup>,
  found: (el: Element) => boolean,
): Promise<void> {
  const tries = Array.from({ length: MAX_TABS });
  const reached = await tries.reduce<Promise<boolean>>(async (done) => {
    if (await done) return true;
    if (document.activeElement && found(document.activeElement)) return true;
    await user.tab();
    return false;
  }, Promise.resolve(false));
  expect(reached || (document.activeElement !== null && found(document.activeElement))).toBe(true);
}
