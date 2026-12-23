/**
 * Markdown as the editor shows it, which is as it is written: the escapes
 * that the JSON service puts into the text of a schema are taken out.
 */
export function plain(markdown) {
  return markdown
    .replace(/\\([\\`*_{}[\]()<>#+\-.!])/g, "$1")
    .replace(/\\\n/g, "\n")
    .replace(/&nbsp;/g, " ");
}
