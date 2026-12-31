// The Link window's pill of Windows key combos (DESIGN Part II "Link window", 7.9): keys
// the viewer's own Windows would take for itself, sent to the remote PC as scan codes.

/** A key by its place on the keyboard: its set-1 scan code, extended for the E0 keys. */
export interface ScanKey {
  scan: number;
  extended: boolean;
}

/** A key pressed or let go, as the host takes it. */
export interface KeyInput {
  kind: "key";
  scan: number;
  extended: boolean;
  down: boolean;
}

export interface Combo {
  label: string;
  /** Pressed in this order and let go in reverse. */
  keys: readonly ScanKey[];
}

const key = (scan: number, extended = false): ScanKey => ({ scan, extended });
const ALT = key(0x38);
const TAB = key(0x0f);
const WIN = key(0x5b, true);
const R = key(0x13);
const D = key(0x20);
const SHIFT = key(0x2a);
const S = key(0x1f);
const CTRL = key(0x1d);
const ESC = key(0x01);
const F4 = key(0x3e);
const PRINT_SCREEN = key(0x37, true);

/** The combos the pill sends, in Part II's order. */
export const COMBOS: readonly Combo[] = [
  { label: "Alt+Tab", keys: [ALT, TAB] },
  { label: "Windows key", keys: [WIN] },
  { label: "Win+R", keys: [WIN, R] },
  { label: "Win+D", keys: [WIN, D] },
  { label: "Win+Shift+S", keys: [WIN, SHIFT, S] },
  { label: "Ctrl+Esc", keys: [CTRL, ESC] },
  { label: "Ctrl+Shift+Esc", keys: [CTRL, SHIFT, ESC] },
  { label: "Alt+F4", keys: [ALT, F4] },
  { label: "Print Screen", keys: [PRINT_SCREEN] },
];

/** The combos Windows takes only from the real keyboard (or a service): never sent. */
export const REFUSED_COMBOS: readonly string[] = ["Win+L", "Ctrl+Alt+Del"];
export const REFUSED_REASON = "Windows only takes this from the real keyboard.";

/** What sending `combo` makes: each key pressed in order, then let go in reverse. */
export function comboEvents(combo: Combo): KeyInput[] {
  const press = (k: ScanKey, down: boolean): KeyInput => ({
    kind: "key",
    scan: k.scan,
    extended: k.extended,
    down,
  });
  return [
    ...combo.keys.map((k) => press(k, true)),
    ...[...combo.keys].reverse().map((k) => press(k, false)),
  ];
}
