// The Link window's words that don't depend on React.

/** The window's title: the PC as it was opened (typed, or saved), never the name the
 * other PC gives itself, which it alone chooses (K1). */
export function linkTitle(target: string): string {
  return target === "" ? "Link" : `${target} (Link)`;
}

/** How the other PC's key was checked before anything was said to it. */
export function checkedWords(byId: boolean): string {
  return byId
    ? "its key gave the id you opened"
    : "its key is the one you accepted for this address";
}

/** What the window says when the other PC's screens blank or show again (K6). */
export function blankNotice(on: boolean): string {
  return on
    ? "The person at that PC now sees black screens, though Start, notifications and a screen plugged in later can still show there."
    : "That PC's screens show again.";
}
