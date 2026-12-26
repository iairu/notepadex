// The microphone and the loudspeakers of a call in the web app (web.rs).
// The browser takes out the echo of the loudspeakers and the noise, and
// evens out how loud somebody is.

const words = (e) => {
  switch (e?.name) {
    case "NotAllowedError":
    case "SecurityError":
      return "the browser does not let NotepadEX use the microphone: allow it for this page, then press Mute twice";
    case "NotFoundError":
    case "OverconstrainedError":
      return "there is no microphone";
    case "NotReadableError":
      return "another program is using the microphone";
    default:
      return `the microphone does not work: ${e?.message || e}`;
  }
};

// tick(rate, sound, waiting, gap) is called about a hundred times a second,
// trouble(speaker, why) when something fails, or works again (no `why`).
export function callOpen(speaker, tick, trouble) {
  const call = { tick, wanted: 0, over: false };
  // (later: what asks for something here may be in the middle of its work)
  call.trouble = (loud, why) => queueMicrotask(() => call.over || trouble(loud, why));
  try {
    // iPhone: the voices also when the ringer is off
    if (navigator.audioSession) navigator.audioSession.type = "play-and-record";
  } catch { /* the default */ }
  const failed = (e) => call.trouble(true, `the browser plays no sound: ${e?.message || e}`);
  try {
    call.context = new AudioContext({ latencyHint: "interactive" });
  } catch (e) {
    failed(e);
    return call;
  }
  const module = new URL(`call.js?v=${globalThis.NOTEPADEX_BUILD ?? ""}`, document.baseURI);
  call.ready = call.context.audioWorklet
    .addModule(module)
    .then(() => {
      if (call.over) return;
      const node = new AudioWorkletNode(call.context, "notepadex-call", {
        numberOfInputs: 1,
        numberOfOutputs: 1,
        outputChannelCount: [1],
        channelCount: 1,
        channelCountMode: "explicit",
      });
      node.port.onmessage = (e) => {
        if (!call.over) tick(call.context.sampleRate, e.data[0], e.data[1], e.data[2]);
      };
      node.connect(call.context.destination);
      call.node = node;
      callSpeaker(call, speaker);
    })
    .catch(failed);
  const resume = () => {
    if (!call.over && call.context.state !== "running") call.context.resume().catch(() => {});
  };
  // (after a phone call on an iPhone, for example)
  call.context.onstatechange = resume;
  resume();
  return call;
}

function closeMicrophone(call) {
  call.source?.disconnect();
  for (const track of call.stream?.getTracks() ?? []) {
    track.onended = null;
    track.stop();
  }
  call.source = call.stream = null;
}

export function callListen(call, on, device) {
  // what was asked for before no longer counts
  const mine = ++call.wanted;
  closeMicrophone(call);
  if (!on || !call.context) return;
  const current = () => !call.over && call.wanted === mine;
  const media = navigator.mediaDevices;
  if (!media?.getUserMedia) {
    call.trouble(false, "this browser has no microphone for pages");
    return;
  }
  const audio = { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 };
  if (device) audio.deviceId = { ideal: device };
  Promise.all([media.getUserMedia({ audio }), call.ready]).then(
    ([stream]) => {
      if (!current() || !call.node) {
        for (const track of stream.getTracks()) track.stop();
        return;
      }
      call.stream = stream;
      call.source = call.context.createMediaStreamSource(stream);
      call.source.connect(call.node);
      call.trouble(false, undefined);
      // it was unplugged: the next one, or this one when it is back
      for (const track of stream.getTracks()) {
        track.onended = () => {
          if (!current()) return;
          call.trouble(false, "the microphone was disconnected");
          setTimeout(() => current() && callListen(call, true, device), 3000);
        };
      }
    },
    (e) => {
      if (current()) call.trouble(false, words(e));
    },
  );
}

export function callSpeaker(call, device) {
  // (only some browsers let a page choose)
  call.context?.setSinkId?.(device || "").catch(() => {});
}

export function callPlay(call, sound) {
  const copy = sound.slice();
  call.node?.port.postMessage(copy, [copy.buffer]);
}

export function callClose(call) {
  call.over = true;
  closeMicrophone(call);
  if (call.node) call.node.port.onmessage = null;
  call.node?.disconnect();
  // what is still playing, such as the last word, ends with it
  call.context?.close().catch(() => {});
  try {
    if (navigator.audioSession) navigator.audioSession.type = "auto";
  } catch { /* the default */ }
}

// deliver([kind, id, name, …])
export function callDevices(deliver) {
  const media = navigator.mediaDevices;
  if (!media?.enumerateDevices) return deliver([]);
  media.enumerateDevices().then(
    (all) => {
      const out = [];
      for (const d of all) {
        const sink = d.kind === "audiooutput" && "setSinkId" in AudioContext.prototype;
        if ((d.kind !== "audioinput" && !sink) || !d.deviceId || d.deviceId === "default") continue;
        out.push(d.kind, d.deviceId, d.label || "Unnamed");
      }
      deliver(out);
    },
    () => deliver([]),
  );
}
