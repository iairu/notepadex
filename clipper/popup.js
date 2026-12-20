// NotepadEX Web Clipper: the popup. It asks the background script to
// look at the page and to clip it.

const $ = (id) => document.getElementById(id);
let tabId;

function status(text, kind = "") {
  $("status").textContent = text;
  $("status").className = kind;
}

function send(message) {
  return chrome.runtime.sendMessage(message).then((answer) => {
    if (!answer || !answer.ok) throw new Error((answer && answer.error) || "No answer");
    return answer.result;
  });
}

async function start() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  tabId = tab && tab.id;
  $("title").value = (tab && tab.title) || "";
  const { tags = "" } = await chrome.storage.local.get("tags");
  $("tags").value = tags;
  try {
    const page = await send({ type: "preview", tabId });
    if (page.title) $("title").value = page.title;
    if (page.hasSelection) {
      $("mode-selection").disabled = false;
      $("mode-selection").checked = true;
    }
  } catch (e) {
    status(e.message, "error");
    $("clip").disabled = true;
  }
  $("title").select();
}

$("clip").addEventListener("click", async () => {
  const mode = document.querySelector("input[name=mode]:checked").value;
  $("clip").disabled = true;
  status("Clipping\u2026");
  try {
    const result = await send({
      type: "clip",
      tabId,
      mode,
      title: $("title").value,
      tags: $("tags").value,
    });
    status(`Saved ${result.path}`, "ok");
    setTimeout(() => window.close(), 1500);
  } catch (e) {
    status(e.message, "error");
    $("clip").disabled = false;
  }
});

document.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !$("clip").disabled) $("clip").click();
});

$("options").addEventListener("click", (e) => {
  e.preventDefault();
  chrome.runtime.openOptionsPage();
});

start();
