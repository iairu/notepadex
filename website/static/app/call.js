// The parts of a voice call and of a shared screen that must go on while the
// page of the NotepadEX web app is busy or in the background. Browsers load
// them from a file only.
if (typeof AudioWorkletProcessor === "function") {
  // Plays what it is sent, hands over what the microphone hears, and tells
  // how much is left to play (crates/nex-voice/src/web.js).
  class Call extends AudioWorkletProcessor {
    constructor() {
      super();
      this.waiting = [];
      this.left = 0;
      this.at = 0;
      this.gap = false;
      this.heard = new Float32Array(Math.round(sampleRate / 100));
      this.filled = 0;
      this.listens = false;
      this.port.onmessage = (e) => {
        this.waiting.push(e.data);
        this.left += e.data.length;
      };
    }
    process(inputs, outputs) {
      const out = outputs[0][0];
      const sound = inputs[0]?.[0];
      for (let i = 0; i < out.length; i++) {
        const first = this.waiting[0];
        if (first) {
          out[i] = first[this.at++];
          this.left--;
          if (this.at === first.length) {
            this.waiting.shift();
            this.at = 0;
          }
        } else {
          this.gap = true;
        }
        if (sound) {
          this.heard[this.filled] = sound[i];
          this.listens = true;
        } else {
          this.heard[this.filled] = 0;
        }
        if (++this.filled === this.heard.length) {
          this.port.postMessage([this.listens ? this.heard.slice() : new Float32Array(0), this.left, this.gap]);
          this.filled = 0;
          this.listens = this.gap = false;
        }
      }
      return true;
    }
  }
  registerProcessor("notepadex-call", Call);
} else {
  // A clock: the timers of a page in the background run once a second at
  // most, those of a worker go on (crates/notepadex/src/platform/web_screen.js).
  setInterval(() => postMessage(0), 100);
}
