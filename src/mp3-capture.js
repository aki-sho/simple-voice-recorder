export async function createMp3Capture(stream, onAudio, onError) {
  const context = new AudioContext({ sampleRate: 48000 });
  let source;
  let node;
  let finish;
  let timer;
  const close = () => {
    clearTimeout(timer);
    node?.port.close();
    source?.disconnect();
    node?.disconnect();
    void context.close().catch(() => {});
  };
  try {
    if (!context.audioWorklet || context.sampleRate !== 48000) {
      throw new Error("48 kHz AudioWorklet capture is unavailable. Update WebView2.");
    }
    await context.audioWorklet.addModule("pcm-worklet.js");
    source = context.createMediaStreamSource(stream);
    node = new AudioWorkletNode(context, "pcm-capture", {
      channelCount: 1,
      channelCountMode: "explicit",
    });
    const stopped = new Promise((resolve) => { finish = resolve; });
    node.port.onmessage = ({ data }) => {
      if (data.type === "pcm") {
        onAudio(new Blob([data.buffer]));
        node.port.postMessage("ack");
      } else if (data.type === "done") {
        finish();
      } else if (data.type === "overrun") {
        onError("MP3 capture could not keep up with the audio input.");
      }
    };
    node.onprocessorerror = () => { onError("The MP3 audio processor stopped."); finish(); };
    // The processor's silent output keeps the graph scheduled.
    source.connect(node).connect(context.destination);
    await context.resume();
    return {
      context, source, close,
      async finish() {
        node.port.postMessage("stop");
        timer = setTimeout(() => {
          onError("The final microphone buffer did not arrive. The last part may be missing.");
          finish();
        }, 5000);
        await stopped;
        clearTimeout(timer);
      },
    };
  } catch (error) {
    close();
    throw error;
  }
}
