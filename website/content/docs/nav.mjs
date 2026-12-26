// The documentation's sections (the tabs under the header) and the order of
// their pages (the sidebar, and Previous / Next). Each page is
// en/<section>/<page>.html, and each section has its overview in
// en/<section>.html. Built by docs.mjs, as part of `node build.mjs`.
export const sections = [
  { slug: "getting-started", pages: ["install", "first-steps", "one-window", "web-app", "coming-from-notepad-plus-plus", "command-line", "updating"] },
  { slug: "editing", pages: ["tabs-and-views", "multiple-cursors", "line-operations", "vim-and-helix", "auto-completion", "snippets", "spell-check", "dictation", "macros", "bookmarks-and-highlighting", "encodings-and-line-endings", "wrap-folding-and-symbols"] },
  { slug: "search", pages: ["find-and-replace", "regular-expressions", "find-in-files", "go-to-file", "structural-search", "search-by-meaning", "search-results"] },
  { slug: "code", pages: ["syntax-highlighting", "user-defined-languages", "language-servers", "outline-and-breadcrumbs", "formatting", "tasks", "terminal", "http-client", "git", "github", "debugger", "test-explorer", "profiler", "notebooks-and-repl", "databases", "compare", "wsl", "dev-containers"] },
  { slug: "files", pages: ["workspace-and-projects", "sessions-and-backup", "local-history", "monitoring", "log-viewer", "data-tree", "csv-tables", "hex-editor", "huge-files", "password-protected-files", "sftp", "image-and-pdf-viewers", "markdown-preview", "live-preview", "note-properties-and-queries", "tasks-and-kanban", "excalidraw-and-drawio", "umlet-diagrams", "printing", "word-epub-and-html", "windows-and-tabs"] },
  { slug: "notes", pages: ["linked-notes-and-graph", "daily-notes-and-templates", "live-markdown", "handwriting-and-recordings", "canvas", "publish-as-website"] },
  { slug: "ai", pages: ["agent-panel", "inline-assist-and-completions"] },
  { slug: "sync", pages: ["collaboration", "voice-calls", "dropbox-sync", "google-drive-onedrive", "synced-sessions", "synced-folders", "encryption", "settings-sync", "own-dropbox-app"] },
  { slug: "integrations", pages: ["claude-mcp", "mcp-clients", "gist-and-webhooks", "web-clipper", "context-servers"] },
  { slug: "extensions", pages: ["notepad-plus-plus-plugins", "notepadex-plugins", "zed-extensions", "themes-and-icon-themes", "slash-commands", "lua-scripts"] },
  { slug: "customize", pages: ["preferences", "dark-mode-and-styles", "title-bar-and-palette", "toolbar-and-tab-bar", "keyboard-shortcuts", "settings-json", "settings-profiles", "fonts", "interface-language", "accessibility"] },
  { slug: "help", pages: ["help-book", "get-help", "troubleshooting", "faq", "whats-new"] },
  // written by the program: see "The Reference section" in ../../README.md
  { slug: "reference", pages: ["shortcuts", "commands", "settings"] },
];
