/** Where a query matched: `indices` are the matched UTF-16 positions in the text. */
export interface FuzzyMatch {
  score: number;
  indices: number[];
}

const WORD_START = 10;
const ADJACENT = 5;
const SKIPPED = 1;

/**
 * Case-insensitive subsequence match with the best score: +10 for a match at a word
 * start, +5 for a match right after the previous one, and -1 for each character
 * skipped before or between matches. Null when the query isn't a subsequence.
 */
export function fuzzyMatch(query: string, text: string): FuzzyMatch | null {
  const q = query.toLowerCase();
  const n = q.length;
  const m = text.length;
  if (n === 0) return { score: 0, indices: [] };
  if (n > m) return null;
  const lower = Array.from({ length: m }, (_, j) =>
    text.charAt(j).toLowerCase(),
  );

  // rows[i][j]: best score with q[0..i] matched and q[i] placed at text[j].
  const rows: Float64Array[] = [];
  const from: Int32Array[] = [];
  let prev: Float64Array | null = null;
  for (let i = 0; i < n; i++) {
    const row = new Float64Array(m).fill(Number.NEGATIVE_INFINITY);
    const back = new Int32Array(m).fill(-1);
    // Best (score + position) of q[i - 1] at least two places back, so the cost of the
    // characters skipped in between applies in constant time.
    let gapBest = Number.NEGATIVE_INFINITY;
    let gapFrom = -1;
    for (let j = i; j < m; j++) {
      if (prev !== null && j >= 2) {
        const k = j - 2;
        const candidate = at(prev, k) + k * SKIPPED;
        if (candidate > gapBest) {
          gapBest = candidate;
          gapFrom = k;
        }
      }
      if (lower[j] !== q.charAt(i)) continue;
      const bonus = isWordStart(text, j) ? WORD_START : 0;
      if (prev === null) {
        row[j] = bonus - j * SKIPPED;
        continue;
      }
      const adjacent = at(prev, j - 1) + ADJACENT;
      const gap = gapBest - (j - 1) * SKIPPED;
      if (adjacent >= gap) {
        row[j] = adjacent + bonus;
        back[j] = j - 1;
      } else {
        row[j] = gap + bonus;
        back[j] = gapFrom;
      }
    }
    rows.push(row);
    from.push(back);
    prev = row;
  }

  let end = -1;
  let best = Number.NEGATIVE_INFINITY;
  const last = rows[n - 1];
  for (let j = 0; last !== undefined && j < m; j++) {
    if (at(last, j) > best) {
      best = at(last, j);
      end = j;
    }
  }
  if (end === -1) return null;
  const indices = new Array<number>(n);
  for (let i = n - 1, j = end; i >= 0; i--) {
    indices[i] = j;
    j = from[i]?.[j] ?? -1;
  }
  return { score: best, indices };
}

function at(row: Float64Array, j: number): number {
  return row[j] ?? Number.NEGATIVE_INFINITY;
}

/** Start of the text, after a non-alphanumeric character, or a camelCase hump. */
function isWordStart(text: string, j: number): boolean {
  if (j === 0) return true;
  const before = text.charAt(j - 1);
  if (!/[\p{L}\p{N}]/u.test(before)) return true;
  const here = text.charAt(j);
  const isLowerBefore = before !== before.toUpperCase();
  const isUpperHere = here !== here.toLowerCase();
  return isLowerBefore && isUpperHere;
}
