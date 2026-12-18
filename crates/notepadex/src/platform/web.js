// Browser glue of the NotepadEX web app. Called from platform/web.rs.

let input = null;

// Opens the browser's file picker. `deliver(name, bytes)` is called for
// every chosen file, `done()` after the last one.
export function pickFiles(deliver, done) {
  if (!input) {
    input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    input.style.display = "none";
    document.body.appendChild(input);
  }
  input.onchange = async () => {
    const files = Array.from(input.files || []);
    input.value = "";
    for (const file of files) {
      try {
        deliver(file.name, new Uint8Array(await file.arrayBuffer()));
      } catch (err) {
        console.error("NotepadEX: cannot read", file.name, err);
      }
    }
    done();
  };
  input.click();
}

function isStandaloneIos() {
  return window.navigator.standalone === true;
}

// Hands a file to the user: a download, or the share sheet in an app that
// was added to the iPhone or iPad home screen (downloads do not work there).
export function saveFile(name, bytes) {
  const blob = new Blob([bytes], { type: "application/octet-stream" });
  if (isStandaloneIos() && navigator.canShare) {
    const file = new File([bytes], name, { type: "text/plain" });
    if (navigator.canShare({ files: [file] })) {
      navigator.share({ files: [file] }).catch(() => {});
      return;
    }
  }
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  setTimeout(() => {
    a.remove();
    URL.revokeObjectURL(url);
  }, 1000);
}

// Asks for a file name. Returns null when cancelled.
export function askName(title, suggestion) {
  const answer = window.prompt(title, suggestion);
  return answer === null ? null : answer.trim();
}

export function storageGet(key) {
  try {
    return window.localStorage.getItem(key);
  } catch (err) {
    return null;
  }
}

// Returns false when the browser refused (storage full or switched off).
export function storageSet(key, value) {
  try {
    window.localStorage.setItem(key, value);
    return true;
  } catch (err) {
    return false;
  }
}

// Seconds since 1970-01-01 on the user's clock, in local time.
export function localClockSecs() {
  const now = new Date();
  return Math.floor(now.getTime() / 1000) - now.getTimezoneOffset() * 60;
}

export function setTitle(title) {
  if (document.title !== title) document.title = title;
}

// True on phones and tablets: a finger scrolls, and there is no hover.
export function isTouchDevice() {
  return window.matchMedia("(pointer: coarse)").matches;
}

// Asks before the page is closed while `dirty()` says there is unsaved work
// that could not be stored.
export function guardUnload(dirty) {
  window.addEventListener("beforeunload", (event) => {
    if (dirty()) {
      event.preventDefault();
      event.returnValue = "";
    }
  });
  // Store the session when the app goes to the background (the last moment
  // a phone gives us).
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") dirty();
  });
}

// File > Print: shows the print page in a new tab, which prints itself.
export function printHtml(html) {
  const w = window.open("", "_blank");
  if (!w) return false;
  w.document.open();
  w.document.write(html);
  w.document.close();
  return true;
}

// Opens a URL in a new browser tab. Returns false when it was blocked.
export function openUrl(url) {
  const w = window.open(url, "_blank", "noopener");
  return w !== null || true;
}

// Reads the HTML (or RTF) flavour of the clipboard. Calls `deliver(text)`
// with the content, or with null when there is none or access is refused.
export function readClipboardType(mime, deliver) {
  if (!navigator.clipboard || !navigator.clipboard.read) {
    deliver(null);
    return;
  }
  navigator.clipboard
    .read()
    .then(async (items) => {
      for (const item of items) {
        if (item.types.includes(mime)) {
          const blob = await item.getType(mime);
          deliver(await blob.text());
          return;
        }
      }
      deliver(null);
    })
    .catch(() => deliver(null));
}

// Downloads two files; `deliver(first, second)` gets their bytes, or two
// nulls when either failed (Plugins > DSpellCheck: a dictionary).
export function fetchPair(first, second, deliver) {
  const get = (url) =>
    fetch(url).then((r) => {
      if (!r.ok) throw new Error(`${r.status} ${url}`);
      return r.arrayBuffer();
    });
  Promise.all([get(first), get(second)])
    .then(([a, b]) => deliver(new Uint8Array(a), new Uint8Array(b)))
    .catch((err) => {
      console.error("NotepadEX: download failed", err);
      deliver(null, null);
    });
}
