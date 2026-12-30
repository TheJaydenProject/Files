// Vim keys (Part II "Editor settings", Keys group): the vimrc's maps and settings put
// in place, and the ex commands :w, :q, :wq, :e and :set doing what Files does.

import { Vim } from "@replit/codemirror-vim";
import { commands } from "../../bindings";
import {
  close,
  openPaths,
  reconfigureAll,
  reload,
  save,
  saveTab,
} from "./editor-actions";
import { activeTab, getStore, setStore } from "./editor-store";
import {
  leaderKeys,
  overridesFrom,
  type ParsedVimrc,
  parseVimrc,
  vimContexts,
} from "./vimrc";

type Problem = { line?: number; text: string };

/**
 * Puts a vimrc's maps in place, after taking away the ones put there before. A map
 * only for operator-pending mode (omap) has no place in vim mode here: it's listed.
 */
function applyMaps(parsed: ParsedVimrc, leader: string): Problem[] {
  Vim.mapclear();
  const problems: Problem[] = [];
  for (const map of parsed.maps) {
    const contexts = vimContexts(map.mode);
    if (contexts.length === 0) {
      // `map` covers operator-pending mode too, beside normal and visual: those stand.
      const isAlsoOther = parsed.maps.some(
        (m) =>
          m !== map && m.mode !== "o" && m.lhs === map.lhs && m.rhs === map.rhs,
      );
      if (!isAlsoOther) {
        problems.push({
          text: `omap ${map.lhs} ${map.rhs} (operator-pending maps can't be done)`,
        });
      }
      continue;
    }
    const lhs = leaderKeys(map.lhs, leader);
    for (const context of contexts) {
      if (map.noremap) Vim.noremap(lhs, map.rhs, context);
      else Vim.map(lhs, map.rhs, context);
    }
  }
  return problems;
}

/**
 * Reads the vimrc `[editor] vimrc` names and applies it: its maps, its leader, and its
 * settings over config.toml's. Its other lines are listed (Review Focus 5).
 */
export async function loadVimrc(): Promise<void> {
  const config = getStore().config;
  if (config === null) return;
  if (!config.vim) {
    Vim.mapclear();
    setStore({ vimOverrides: {}, vimProblems: [] });
    reconfigureAll();
    return;
  }
  const result = await commands.editorVimrc();
  if (result.status === "error") {
    Vim.mapclear();
    setStore({
      vimOverrides: {},
      vimProblems: [{ text: result.error.message }],
    });
    reconfigureAll();
    return;
  }
  if (result.data === null) {
    Vim.mapclear();
    setStore({ vimOverrides: {}, vimProblems: [] });
    reconfigureAll();
    return;
  }
  const parsed = parseVimrc(result.data.text);
  const leader = parsed.leader ?? config.leader;
  const mapProblems = applyMaps(parsed, leader);
  setStore({
    vimOverrides: overridesFrom(parsed.settings),
    vimProblems: [...parsed.problems, ...mapProblems],
  });
  reconfigureAll();
}

let isExDefined = false;

/** :w, :q, :wq, :e and :set, defined once for every editor in the window. */
export function defineExCommands(): void {
  if (isExDefined) return;
  isExDefined = true;
  Vim.defineEx("write", "w", (_cm, params) => {
    const path = params.argString.trim();
    const tab = activeTab();
    if (path !== "" && tab !== undefined) void saveTab(tab, path);
    else void save(false);
  });
  Vim.defineEx("quit", "q", () => close("this"));
  Vim.defineEx("wq", "wq", () => {
    void (async () => {
      const tab = activeTab();
      if (tab === undefined) return;
      if (tab.path === null) {
        void save(false);
        return;
      }
      if (await saveTab(tab, tab.path)) close("this");
    })();
  });
  Vim.defineEx("edit", "e", (_cm, params) => {
    const path = params.argString.trim();
    if (path === "") void reload();
    else void openPaths([path]);
  });
  Vim.defineEx("set", "se", (_cm, params) => {
    const parsed = parseVimrc(`set ${params.argString}`);
    if (parsed.problems.length > 0) {
      setStore({
        problem: `:set ${params.argString.trim()} isn't something Files can do.`,
      });
      return;
    }
    setStore({
      vimOverrides: {
        ...getStore().vimOverrides,
        ...overridesFrom(parsed.settings),
      },
    });
    reconfigureAll();
  });
}
