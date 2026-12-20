// NotepadEX Web Clipper: the background script (a service worker in
// Chrome, an event page in Firefox). It injects markdown.js into the tab
// being clipped and posts the note to NotepadEX's receiver on this
// computer, http://127.0.0.1:<port>/clip, with the pairing key.

const DEFAULTS = { port: 39218, key: "", tags: "" };

async function settings() {
  const stored = await chrome.storage.local.get(Object.keys(DEFAULTS));
  return { ...DEFAULTS, ...stored };
}

function receiver(port, path) {
  return `http://127.0.0.1:${Number(port) || DEFAULTS.port}${path}`;
}

function splitTags(text) {
  return String(text || "")
    .split(/[,\s]+/)
    .map((t) => t.replace(/^#/, "").trim())
    .filter(Boolean);
}

async function inject(tabId) {
  await chrome.scripting.executeScript({ target: { tabId }, files: ["markdown.js"] });
}

async function runInTab(tabId, func, args = []) {
  try {
    await inject(tabId);
    const [frame] = await chrome.scripting.executeScript({ target: { tabId }, func, args });
    if (!frame) throw new Error("no answer");
    if (frame.error) throw new Error(frame.error.message || String(frame.error));
    return frame.result;
  } catch (e) {
    const text = String((e && e.message) || e);
    if (/Nothing is selected/.test(text)) throw new Error("Nothing is selected on the page.");
    throw new Error(`This page can't be clipped (${text}).`);
  }
}

async function preview(tabId) {
  return runInTab(tabId, () => globalThis.__nexMarkdown.preview());
}

async function extract(tabId, mode) {
  return runInTab(tabId, (m) => globalThis.__nexMarkdown.extract(m), [mode]);
}

async function request(path, init = {}) {
  const s = await settings();
  if (!s.key) {
    throw new Error(
      "Paste the pairing key from NotepadEX (Tools > Integrations > Web Clipper) into the clipper's options first.",
    );
  }
  let response;
  try {
    response = await fetch(receiver(s.port, path), {
      ...init,
      headers: { ...(init.headers || {}), Authorization: `Bearer ${s.key}` },
    });
  } catch {
    throw new Error(
      `NotepadEX doesn't answer on port ${s.port}. Start it and turn on Tools > Integrations > Web Clipper.`,
    );
  }
  let body = {};
  try {
    body = await response.json();
  } catch {
    // no JSON
  }
  if (!response.ok) throw new Error(body.error || `NotepadEX answered ${response.status}.`);
  return body;
}

// Clips the tab: `mode` is "article", "page" or "selection"; `title` and
// `tags` are what the popup changed.
async function clip(tabId, mode, overrides = {}) {
  const page = await extract(tabId, mode);
  if (!page.markdown.trim()) throw new Error("There is no text to clip on this page.");
  const s = await settings();
  const tags = overrides.tags !== undefined ? splitTags(overrides.tags) : splitTags(s.tags);
  const note = {
    title: (overrides.title || "").trim() || page.title,
    url: page.url,
    markdown: page.markdown,
    tags,
    selection: mode === "selection",
  };
  return request("/clip", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(note),
  });
}

async function flash(tabId, ok) {
  try {
    await chrome.action.setBadgeBackgroundColor({ tabId, color: ok ? "#2e7d32" : "#c62828" });
    await chrome.action.setBadgeText({ tabId, text: ok ? "\u2713" : "!" });
    setTimeout(() => chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {}), 4000);
  } catch {
    // the tab is gone
  }
}

// Clips from the context menu or the keyboard shortcut: no popup to show
// the result in, so the badge does.
async function clipQuietly(tab, mode) {
  if (!tab || tab.id === undefined) return;
  try {
    await clip(tab.id, mode);
    await flash(tab.id, true);
  } catch (e) {
    console.warn("NotepadEX Web Clipper:", e.message);
    await chrome.action.setTitle({ tabId: tab.id, title: `Clip to NotepadEX: ${e.message}` }).catch(() => {});
    await flash(tab.id, false);
  }
}

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "nex-clip-selection",
      title: "Clip selection to NotepadEX",
      contexts: ["selection"],
    });
    chrome.contextMenus.create({
      id: "nex-clip-article",
      title: "Clip article to NotepadEX",
      contexts: ["page"],
    });
    chrome.contextMenus.create({
      id: "nex-clip-page",
      title: "Clip whole page to NotepadEX",
      contexts: ["page"],
    });
  });
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  const mode = {
    "nex-clip-selection": "selection",
    "nex-clip-article": "article",
    "nex-clip-page": "page",
  }[info.menuItemId];
  if (mode) clipQuietly(tab, mode);
});

chrome.commands.onCommand.addListener(async (command, tab) => {
  if (command !== "clip-page") return;
  if (!tab) [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  let mode = "article";
  try {
    if ((await preview(tab.id)).hasSelection) mode = "selection";
  } catch {
    // clip() says why
  }
  clipQuietly(tab, mode);
});

// The popup and the options page.
chrome.runtime.onMessage.addListener((message, _sender, reply) => {
  const work = {
    preview: () => preview(message.tabId),
    clip: () => clip(message.tabId, message.mode, { title: message.title, tags: message.tags }),
    ping: () => request("/ping"),
  }[message && message.type];
  if (!work) return false;
  work().then(
    (result) => reply({ ok: true, result }),
    (e) => reply({ ok: false, error: String((e && e.message) || e) }),
  );
  return true; // the answer comes later
});
