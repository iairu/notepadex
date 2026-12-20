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

// File > Print: the PDF of the printed pages in the browser's print dialog,
// from a hidden frame. Safari (and the iPhone and iPad) print a PDF only
// from a tab of its own, so there it opens in a new tab with its Print
// button. Returns false when the new tab was blocked.
export function printPdf(bytes) {
  const blob = new Blob([bytes], { type: "application/pdf" });
  const url = URL.createObjectURL(blob);
  const ua = navigator.userAgent;
  const safari = /^((?!chrome|chromium|android|crios|fxios).)*safari/i.test(ua) || /iPad|iPhone|iPod/.test(ua);
  const later = () => setTimeout(() => URL.revokeObjectURL(url), 10 * 60 * 1000);
  if (safari) {
    later();
    return window.open(url, "_blank") !== null;
  }
  const frame = document.createElement("iframe");
  frame.style.cssText = "position:fixed;right:0;bottom:0;width:0;height:0;border:0;visibility:hidden";
  frame.src = url;
  frame.addEventListener("load", () => {
    try {
      frame.contentWindow.focus();
      frame.contentWindow.print();
    } catch (e) {
      window.open(url, "_blank");
    }
    setTimeout(() => {
      frame.remove();
      URL.revokeObjectURL(url);
    }, 10 * 60 * 1000);
  });
  document.body.appendChild(frame);
  return true;
}

// The browser's language, such as "en-US": the paper of its region.
export function browserLanguage() {
  return navigator.language || "";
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

// Puts HTML and its text on the clipboard (NppExport's Copy HTML). False
// when the browser has no ClipboardItem.
export function writeClipboardHtml(text, html) {
  if (!navigator.clipboard || !navigator.clipboard.write || typeof ClipboardItem === "undefined") {
    return false;
  }
  const item = new ClipboardItem({
    "text/plain": new Blob([text], { type: "text/plain" }),
    "text/html": new Blob([html], { type: "text/html" }),
  });
  navigator.clipboard.write([item]).catch(() => navigator.clipboard.writeText(text).catch(() => {}));
  return true;
}

// Fetches a font of the web app (fonts/). Calls `deliver(bytes)` with its
// bytes, or with null when it cannot be fetched (offline on a first visit).
export function fetchFont(url, deliver) {
  fetch(url)
    .then((r) => (r.ok ? r.arrayBuffer() : null))
    .then((b) => deliver(b ? new Uint8Array(b) : null))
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

// A short alert tone (Preferences > MISC. > "Mute all sounds" unchecked),
// as the system's beep on the desktop. One audio context for the page.
let beepContext = null;
export function beep() {
  try {
    const Ctx = window.AudioContext || window.webkitAudioContext;
    if (!Ctx) return;
    beepContext = beepContext || new Ctx();
    const ctx = beepContext;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.value = 880;
    gain.gain.setValueAtTime(0.15, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.15);
    osc.connect(gain).connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.15);
  } catch (_) {
    // no sound in this browser
  }
}
