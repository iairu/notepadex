// What the website's scripts do with HTML.

/** HTML without its tags. The result has no "<", also when a tag never ends. */
export function stripTags(html) {
  const [first, ...rest] = html.split("<");
  // each piece begins inside a tag, which ends at the first ">"
  return first + rest.map((piece) => piece.slice(piece.indexOf(">") + 1)).join("");
}
