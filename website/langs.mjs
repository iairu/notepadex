// The languages of the website and the documentation, shared by build.mjs
// and docs.mjs. English is the source; every other language is published
// when its translation exists:
//
//   content/i18n/<code>.json         the words of the site's frame
//   content/i18n/<code>/pages/*.html  translated pages (content/pages/)
//   content/i18n/<code>/news/*.html   translated news items
//   content/docs/i18n/<code>.json    the words of the docs' frame
//   content/docs/<code>/              translated docs pages
//
// A page is published at /<slug>/<path> (/sk/compare/, /sk/docs/...), with
// hreflang links between the languages that have it.
export const LANGS = [
  ["en", "English", "en_GB"], ["cs", "Čeština", "cs_CZ"], ["de", "Deutsch", "de_DE"], ["es", "Español", "es_ES"],
  ["fr", "Français", "fr_FR"], ["id", "Bahasa Indonesia", "id_ID"], ["it", "Italiano", "it_IT"], ["hu", "Magyar", "hu_HU"],
  ["nl", "Nederlands", "nl_NL"], ["pl", "Polski", "pl_PL"], ["pt-BR", "Português (Brasil)", "pt_BR"], ["ro", "Română", "ro_RO"],
  ["sk", "Slovenčina", "sk_SK"], ["sv", "Svenska", "sv_SE"], ["vi", "Tiếng Việt", "vi_VN"], ["tr", "Türkçe", "tr_TR"],
  ["ru", "Русский", "ru_RU"], ["uk", "Українська", "uk_UA"], ["hi", "हिन्दी", "hi_IN"], ["ja", "日本語", "ja_JP"],
  ["ko", "한국어", "ko_KR"], ["zh-CN", "简体中文", "zh_CN"], ["zh-TW", "繁體中文", "zh_TW"],
].map(([code, name, locale]) => {
  const slug = code.toLowerCase();
  const prefix = code === "en" ? "" : `/${slug}`;
  return { code, name, locale, slug, prefix, base: `${prefix}/docs` };
});
