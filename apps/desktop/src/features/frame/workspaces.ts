import type {
  LayoutDto_Deserialize,
  LayoutDto_Serialize,
} from "../../bindings";

/** What the workspace actions need (B-38); the app passes Files' own. */
export interface WorkspaceDeps {
  /** Keeps `layout` as `name`; the refusal's words, or null. */
  save(name: string, layout: LayoutDto_Deserialize): Promise<string | null>;
  /** The layout kept as `name`, or the refusal's words. */
  open(name: string): Promise<LayoutDto_Serialize | string>;
  /** Takes `name` out; the refusal's words, or null. */
  remove(name: string): Promise<string | null>;
  /** The window tab shown, as Rust keeps layouts; null before it loads. */
  currentLayout(): LayoutDto_Deserialize | null;
  /** The window tab shown takes `layout`. */
  restoreLayout(layout: LayoutDto_Serialize): void;
  notify(message: string): void;
}

/** The longest name Rust keeps (commands/layout.rs). */
const NAME_MAX = 100;

/** Why `name` won't do as a workspace's name; null when it will. */
export function workspaceNameProblem(name: string): string | null {
  const trimmed = name.trim();
  if (trimmed === "") return "Type a name for the workspace.";
  if ([...trimmed].length > NAME_MAX) {
    return `A workspace's name can be at most ${NAME_MAX} characters.`;
  }
  return null;
}

/** The kept workspace saving as `name` would replace (names match in any case). */
export function replacesWorkspace(
  name: string,
  names: readonly string[],
): string | null {
  const wanted = name.trim().toLowerCase();
  return names.find((n) => n.toLowerCase() === wanted) ?? null;
}

/**
 * Save workspace…: the window tab shown, kept as `name`. The words for the dialog to
 * show when it won't do or Rust refused; null once it's kept.
 */
export async function saveWorkspaceAs(
  name: string,
  deps: WorkspaceDeps,
): Promise<string | null> {
  const problem = workspaceNameProblem(name);
  if (problem !== null) return problem;
  const layout = deps.currentLayout();
  if (layout === null) return "The window's layout isn't loaded yet.";
  const trimmed = name.trim();
  const refusal = await deps.save(trimmed, layout);
  if (refusal !== null) return refusal;
  deps.notify(`Saved the workspace “${trimmed}”.`);
  return null;
}

/** Open workspace…: the window tab shown takes the layout kept as `name`. */
export async function openWorkspaceNamed(
  name: string,
  deps: WorkspaceDeps,
): Promise<void> {
  const layout = await deps.open(name);
  if (typeof layout === "string") deps.notify(layout);
  else deps.restoreLayout(layout);
}

/** Delete workspace…: takes `name` out; the others stay. */
export async function deleteWorkspaceNamed(
  name: string,
  deps: WorkspaceDeps,
): Promise<void> {
  const refusal = await deps.remove(name);
  deps.notify(refusal ?? `Deleted the workspace “${name}”.`);
}
