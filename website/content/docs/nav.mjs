// The documentation's sections (the tabs under the header) and the order of
// their pages (the sidebar, and Previous / Next). Each page is
// en/<section>/<page>.html, and each section has its overview in
// en/<section>.html. Built by docs.mjs, as part of `node build.mjs`.
export const sections = [
  { slug: "getting-started", pages: ["install", "first-steps", "web-app", "coming-from-notepad-plus-plus", "command-line", "updating"] },
  { slug: "editing", pages: ["tabs-and-views", "multiple-cursors", "line-operations", "auto-completion", "dictation", "macros", "bookmarks-and-highlighting", "encodings-and-line-endings", "wrap-folding-and-symbols"] },
  { slug: "search", pages: ["find-and-replace", "regular-expressions", "find-in-files", "structural-search", "search-by-meaning", "search-results"] },
  { slug: "code", pages: ["syntax-highlighting", "user-defined-languages", "language-servers", "outline-and-breadcrumbs", "formatting", "tasks", "terminal", "git", "github", "debugger", "databases", "compare", "wsl", "dev-containers"] },
  { slug: "files", pages: ["workspace-and-projects", "sessions-and-backup", "local-history", "monitoring", "log-viewer", "data-tree", "sftp", "image-and-pdf-viewers", "markdown-preview", "linked-notes-and-graph", "note-properties-and-queries", "tasks-and-kanban", "printing", "word-epub-and-html", "windows-and-tabs"] },
  { slug: "sync", pages: ["dropbox-sync", "google-drive-onedrive", "synced-sessions", "settings-sync", "own-dropbox-app"] },
  { slug: "integrations", pages: ["claude-mcp", "mcp-clients", "gist-and-webhooks", "context-servers"] },
  { slug: "extensions", pages: ["notepad-plus-plus-plugins", "zed-extensions", "themes-and-icon-themes", "slash-commands", "lua-scripts"] },
  { slug: "customize", pages: ["preferences", "dark-mode-and-styles", "title-bar-and-palette", "toolbar-and-tab-bar", "keyboard-shortcuts", "interface-language", "accessibility"] },
  { slug: "help", pages: ["get-help", "troubleshooting", "faq", "whats-new"] },
];
