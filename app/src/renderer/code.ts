// The pairing code as people meet it: nine letters and digits shown in groups of three ("TG3 5TL M57"). The Manager
// draws it from 23456789ABCDEFGHJKLMNPQRSTUVWXYZ and the app matches it case-insensitively, so anything that is not a
// letter or a digit (spaces, dashes, a newline) is dropped, the rest is uppercased and split 3 + 3 + 3.

/** The three groups of whatever was typed or pasted; fewer when it is shorter than a whole code. */
export function parseCode(text: string): string[] {
  const all = text.replace(/[^a-zA-Z0-9]/g, "").toUpperCase().slice(0, 9);
  return [all.slice(0, 3), all.slice(3, 6), all.slice(6, 9)];
}

/** The nine characters to send, or null while the boxes do not hold a whole code. */
export function wholeCode(groups: string[]): string | null {
  const c = groups.join("");
  return c.length === 9 ? c : null;
}
