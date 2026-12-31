/**
 * A button's accessible name holding the words it shows (WCAG 2.5.3, label in name):
 * `title`, with `shown` before it when the title doesn't already hold it, so a person
 * using speech control can say what they see ("1:1, Actual pixels").
 */
export function nameWithShown(title: string, shown: string): string {
  return title.toLowerCase().includes(shown.toLowerCase())
    ? title
    : `${shown}, ${title}`;
}
