// NotepadEX Web Clipper: the options page.

const $ = (id) => document.getElementById(id);
const RECEIVER = { origins: ["http://127.0.0.1/*"] };

function status(text, kind = "") {
  $("status").textContent = text;
  $("status").className = kind;
}

async function load() {
  const s = await chrome.storage.local.get(["key", "port", "tags"]);
  $("key").value = s.key || "";
  $("port").value = s.port || 39218;
  $("tags").value = s.tags || "";
}

async function save() {
  const port = Number($("port").value);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) {
    throw new Error("The port is a number from 1024 to 65535.");
  }
  await chrome.storage.local.set({
    key: $("key").value.trim(),
    port,
    tags: $("tags").value.trim(),
  });
}

// Firefox may leave the permission to reach NotepadEX for the user to
// grant; asking needs a click, which these buttons are.
async function allowReceiver() {
  if (!chrome.permissions) return;
  if (await chrome.permissions.contains(RECEIVER)) return;
  if (!(await chrome.permissions.request(RECEIVER))) {
    throw new Error("The clipper needs permission to reach NotepadEX on 127.0.0.1.");
  }
}

$("save").addEventListener("click", async () => {
  try {
    await allowReceiver();
    await save();
    status("Saved.", "ok");
  } catch (e) {
    status(e.message, "error");
  }
});

$("test").addEventListener("click", async () => {
  try {
    await allowReceiver();
    await save();
    status("Connecting\u2026");
    const answer = await chrome.runtime.sendMessage({ type: "ping" });
    if (!answer || !answer.ok) throw new Error((answer && answer.error) || "No answer");
    status(`Connected to NotepadEX ${answer.result.version}. Clips go to ${answer.result.folder}`, "ok");
  } catch (e) {
    status(e.message, "error");
  }
});

load();
