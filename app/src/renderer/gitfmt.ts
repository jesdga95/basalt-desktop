// What the Changes panel says about git, as plain functions: the commit button, a commit's age, a file's letter.

/** The commit button: what is staged when anything is, else every change. */
export const commitLabel = (staged: number): string => (staged > 0 ? `Commit ${staged} staged` : "Commit all");

/** A commit's age from its time in seconds: "Just now", "5 min ago", "3 h ago", "Yesterday", "4 days ago", then the date. */
export function age(sec: number, now = Date.now()): string {
  const min = Math.round((now / 1000 - sec) / 60);
  if (min < 1) return "Just now";
  if (min < 60) return `${min} min ago`;
  const hours = Math.round(min / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.round(hours / 24);
  if (days === 1) return "Yesterday";
  if (days < 30) return `${days} days ago`;
  return new Date(sec * 1000).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
}

/** A file's status letter's word, for its title and screen readers. */
export const LETTER: Record<string, string> = { M: "Changed", A: "Added", D: "Deleted", R: "Renamed", U: "Untracked", C: "In conflict" };

/** A path as its folder (dimmed) and its name. */
export function splitPath(p: string): [string, string] {
  const at = p.lastIndexOf("/");
  return [p.slice(0, at + 1), p.slice(at + 1)];
}

/** A branch name git takes: no spaces, no "..", no leading "-", none of ~^:?*[\ and no ending in "/" or ".lock". */
export function branchProblem(name: string): string {
  if (!name) return "Give it a name.";
  if (/\s|\.\.|^[-/.]|[~^:?*[\\]|\/$|\.lock$|@\{/.test(name)) return "Git does not take that name.";
  return "";
}
