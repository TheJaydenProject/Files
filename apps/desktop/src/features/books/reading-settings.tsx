import { type KeyboardEvent, useRef, useState } from "react";
import {
  BOOK_SETTINGS,
  type BookGroup,
  type BookKey,
  type BookSetting,
  type BookValues,
  clampSetting,
} from "./settings-model";

/** The window's nine tabs (Part II): the settings' six groups, then the book's own. */
const TABS = [
  { id: "font", label: "Font" },
  { id: "spacing", label: "Spacing" },
  { id: "layout", label: "Layout" },
  { id: "marks", label: "Header and footer" },
  { id: "colours", label: "Colours" },
  { id: "styles", label: "Book styles" },
  { id: "server", label: "Server" },
  { id: "progress", label: "Progress" },
  { id: "last", label: "Last read" },
] as const;

type TabId = (typeof TABS)[number]["id"];

const GROUPS = new Set<string>([
  "font",
  "spacing",
  "layout",
  "marks",
  "colours",
  "styles",
]);

/** Part II's words for the books' server, which waits on Q-4. */
export const NO_BOOKS_SERVER = "Needs the books' server, not set up yet.";

/** Where the reader is in the book, for the Progress tab. */
export interface BookProgress {
  chapter: string;
  /** 0 to 1. */
  fraction: number;
}

function SettingRow({
  setting,
  value,
  onChange,
}: {
  setting: BookSetting;
  value: string | number | boolean;
  onChange(value: string | number | boolean): void;
}) {
  const { control, title, says, name } = setting;
  const id = `book-setting-${name.slice("books.".length)}`;
  const hint = says === undefined ? null : <small>{says}</small>;
  switch (control.kind) {
    case "choice":
      return (
        <label className="book-setting" htmlFor={id}>
          <span>{title}</span>
          {hint}
          <select
            id={id}
            value={String(value)}
            onChange={(e) => onChange(clampSetting(name, e.target.value))}
          >
            {control.options.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </select>
        </label>
      );
    case "number":
      return (
        <label className="book-setting" htmlFor={id}>
          <span>{title}</span>
          {hint}
          <span className="book-setting-number">
            <input
              id={id}
              type="number"
              min={control.least}
              max={control.most}
              step={control.step}
              value={Number(value)}
              onChange={(e) =>
                onChange(clampSetting(name, e.target.valueAsNumber))
              }
            />
            <span>
              {control.none !== undefined && value === control.least
                ? control.none
                : control.unit}
            </span>
          </span>
        </label>
      );
    case "switch":
      return (
        <label className="book-setting book-setting-switch" htmlFor={id}>
          <input
            id={id}
            type="checkbox"
            role="switch"
            aria-checked={value === true}
            checked={value === true}
            onChange={(e) => onChange(e.target.checked)}
          />
          <span>{title}</span>
          {hint}
        </label>
      );
    case "colour":
      return (
        <label className="book-setting" htmlFor={id}>
          <span>{title}</span>
          <input
            id={id}
            type="color"
            value={String(value)}
            onChange={(e) => onChange(clampSetting(name, e.target.value))}
          />
        </label>
      );
  }
}

/**
 * Reading settings (`A`, Part II "Books reading settings"): the nine tabs over the
 * book. A change shows at once and is kept in `[books]`.
 */
export function ReadingSettings({
  values,
  progress,
  lastReadMs,
  onChange,
  onClose,
}: {
  values: BookValues;
  progress: BookProgress | null;
  /** When this book was last read before now; null the first time. */
  lastReadMs: number | null;
  onChange(key: BookKey, value: string | number | boolean): void;
  onClose(): void;
}) {
  const [tab, setTab] = useState<TabId>("font");
  const tabsRef = useRef<HTMLDivElement>(null);
  // Left and Right move between the tabs, as a tab list does.
  const onTabKey = (e: KeyboardEvent<HTMLButtonElement>) => {
    const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    const at = TABS.findIndex((t) => t.id === tab);
    const next = TABS[(at + step + TABS.length) % TABS.length];
    if (next === undefined) return;
    setTab(next.id);
    tabsRef.current
      ?.querySelector<HTMLButtonElement>(`#book-tab-${next.id}`)
      ?.focus();
  };
  const panel = () => {
    if (GROUPS.has(tab)) {
      return BOOK_SETTINGS.filter((s) => s.group === (tab as BookGroup)).map(
        (setting) => {
          const key = setting.name.slice("books.".length) as BookKey;
          return (
            <SettingRow
              key={setting.name}
              setting={setting}
              value={values[key]}
              onChange={(value) => onChange(key, value)}
            />
          );
        },
      );
    }
    if (tab === "server") return <p>{NO_BOOKS_SERVER}</p>;
    if (tab === "progress") {
      return progress === null ? (
        <p>The book is still opening.</p>
      ) : (
        <p>
          {Math.round(progress.fraction * 100)}% through the book
          {progress.chapter === "" ? "." : `, in “${progress.chapter}”.`}
        </p>
      );
    }
    return (
      <p>
        {lastReadMs === null
          ? "This is the first time this book is read in Files."
          : `Last read ${new Date(lastReadMs).toLocaleString()}.`}
      </p>
    );
  };
  return (
    <div className="book-settings" role="dialog" aria-label="Reading settings">
      <div
        ref={tabsRef}
        className="book-settings-tabs"
        role="tablist"
        aria-label="Reading settings"
      >
        {TABS.map((t) => (
          <button
            key={t.id}
            id={`book-tab-${t.id}`}
            type="button"
            role="tab"
            aria-selected={tab === t.id}
            aria-controls="book-settings-panel"
            tabIndex={tab === t.id ? 0 : -1}
            onClick={() => setTab(t.id)}
            onKeyDown={onTabKey}
          >
            {t.label}
          </button>
        ))}
      </div>
      <div
        id="book-settings-panel"
        className="book-settings-panel"
        role="tabpanel"
        aria-labelledby={`book-tab-${tab}`}
      >
        {panel()}
      </div>
      <button type="button" className="button" onClick={onClose}>
        Close
      </button>
    </div>
  );
}
