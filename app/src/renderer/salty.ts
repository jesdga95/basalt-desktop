// Salty's book mode on the page: the docs sections found for a question, as a list. Salty itself (its prompt, its tools
// and the live state it reads) is the agent's.
export interface DocHit { path: string; heading: string; snippet: string }
/** A docs snippet as one plain line: no table pipes, code ticks or emphasis marks, up to the first sentence end. */
export function plainLine(snippet: string): string {
  const t = snippet.replace(/^\.\.\./, "").replace(/\|\s*-{3,}\s*/g, " ").replace(/[|`*_#>]/g, " ").replace(/\s+/g, " ").trim();
  const end = t.search(/[.!?](\s|$)/);
  return end >= 12 ? t.slice(0, end + 1) : t;
}

/** The section whose heading shares the most words with the question, when one shares at least one. */
export function bestHeading(q: string, hits: DocHit[]): DocHit | null {
  const words = new Set(q.toLowerCase().split(/\W+/).filter((w) => w.length > 2));
  let best: DocHit | null = null, score = 0;
  for (const h of hits) {
    const n = h.heading.toLowerCase().split(/\W+/).filter((w) => words.has(w)).length;
    if (n > score) { best = h; score = n; }
  }
  return best;
}
