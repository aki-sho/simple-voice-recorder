const FRAME_BATCH = 12000;
const MAX_IN_FLIGHT = 8;

class PcmCapture extends AudioWorkletProcessor {
  constructor() {
    super();
    this.samples = new Int16Array(FRAME_BATCH);
    this.length = 0;
    this.inFlight = 0;
    this.stopped = false;
    this.port.onmessage = ({ data }) => {
      if (data === "ack") {
        this.inFlight -= 1;
      } else if (data === "stop") {
        this.stopped = true;
        this.send();
        this.port.postMessage({ type: "done" });
      }
    };
  }

  send() {
    if (!this.length) return;
    const buffer = this.length === FRAME_BATCH ? this.samples.buffer : this.samples.slice(0, this.length).buffer;
    this.port.postMessage({ type: "pcm", buffer }, [buffer]);
    this.samples = new Int16Array(FRAME_BATCH);
    this.length = 0;
    this.inFlight += 1;
  }

  process(inputs) {
    const mono = inputs[0]?.[0];
    if (!mono || this.stopped) return true;
    if (this.inFlight >= MAX_IN_FLIGHT) {
      this.stopped = true;
      this.port.postMessage({ type: "overrun" });
      return true;
    }
    for (const sample of mono) {
      const bounded = Math.max(-1, Math.min(1, sample));
      this.samples[this.length++] = bounded * (bounded < 0 ? 0x8000 : 0x7fff);
      if (this.length === FRAME_BATCH) this.send();
    }
    return true;
  }
}

registerProcessor("pcm-capture", PcmCapture);
