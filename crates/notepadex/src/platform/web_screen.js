// The screen, window or tab that is shown to others from the web app
// (collab/screen/web.rs). The browser asks which one, and shows all the time
// that it is shared.

const words = (e) => {
  switch (e?.name) {
    // (the user pressed Cancel, or the system does not allow it)
    case "NotAllowedError":
    case "AbortError":
      return "";
    case "NotReadableError":
      return "the system does not let the browser see the screen";
    default:
      return `the browser cannot show the screen: ${e?.message || e}`;
  }
};

// tick() is called about ten times a second once there are pictures, and
// ended(why) when it is over; nothing in `why` when the user ended it.
export function screenOpen(tick, ended) {
  const screen = { over: false, fresh: false };
  const end = (why) => {
    if (screen.over) return;
    screenClose(screen);
    ended(why);
  };
  const media = navigator.mediaDevices;
  if (!media?.getDisplayMedia) {
    queueMicrotask(() => end("this browser cannot share a screen"));
    return screen;
  }
  media.getDisplayMedia({ video: { frameRate: { ideal: 10, max: 15 } }, audio: false }).then(
    async (stream) => {
      screen.stream = stream;
      const [track] = stream.getVideoTracks();
      if (screen.over || !track) {
        for (const t of stream.getTracks()) t.stop();
        return end("there is no picture");
      }
      track.contentHint = "text";
      track.onended = () => end("");
      if (typeof MediaStreamTrackProcessor === "function") read(screen, track);
      else await play(screen, stream);
      if (screen.over) return;
      // (its timers go on while the page is in the background)
      const url = new URL(`call.js?v=${globalThis.NOTEPADEX_BUILD ?? ""}`, document.baseURI);
      screen.clock = new Worker(url);
      screen.clock.onmessage = () => screen.over || tick();
    },
  ).catch((e) => end(words(e)));
  return screen;
}

// Frame by frame, where the browser has that: it needs no page in sight.
async function read(screen, track) {
  screen.reader = new MediaStreamTrackProcessor({ track, maxBufferSize: 1 }).readable.getReader();
  try {
    for (;;) {
      const { done, value } = await screen.reader.read();
      if (done) return;
      screen.frame?.close();
      screen.frame = value;
      screen.fresh = true;
      if (screen.over) return void drop(screen);
    }
  } catch { /* the track ended */ }
}

function drop(screen) {
  screen.frame?.close();
  screen.frame = null;
}

async function play(screen, stream) {
  const video = document.createElement("video");
  video.muted = true;
  video.playsInline = true;
  video.srcObject = stream;
  screen.video = video;
  await video.play();
}

// The size of the picture there is now, or nothing.
export function screenSize(screen) {
  if (screen.frame) {
    if (!screen.fresh) return undefined;
    return new Uint32Array([screen.frame.displayWidth, screen.frame.displayHeight]);
  }
  const v = screen.video;
  if (!v?.videoWidth) return undefined;
  return new Uint32Array([v.videoWidth, v.videoHeight]);
}

// The picture in this size.
export function screenLook(screen, width, height) {
  const from = screen.frame ?? screen.video;
  if (!from) return undefined;
  if (screen.canvas?.width !== width || screen.canvas?.height !== height) {
    screen.canvas = document.createElement("canvas");
    screen.canvas.width = width;
    screen.canvas.height = height;
    screen.pen = screen.canvas.getContext("2d", { alpha: false, willReadFrequently: true });
  }
  screen.pen.drawImage(from, 0, 0, width, height);
  screen.fresh = false;
  const { data } = screen.pen.getImageData(0, 0, width, height);
  return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
}

export function screenClose(screen) {
  screen.over = true;
  screen.clock?.terminate();
  for (const t of screen.stream?.getTracks() ?? []) {
    t.onended = null;
    t.stop();
  }
  screen.reader?.cancel().catch(() => {});
  drop(screen);
  if (screen.video) screen.video.srcObject = null;
}
