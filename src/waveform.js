export function inputWaveform(canvas, stream, capture) {
  const drawing = canvas.getContext?.("2d");
  if (!drawing || typeof AudioContext !== "function") return;

  let visualizerContext;
  let analyser;
  let source;
  let connected = false;
  let timer;
  const stop = () => {
    window.clearInterval(timer);
    if (connected) {
      try { source.disconnect(analyser); } catch {}
    }
    visualizerContext?.close().catch(() => {});
    drawing.clearRect(0, 0, canvas.width, canvas.height);
  };
  try {
    // MP3 already has an input graph. For WebM open a separate, silent tap.
    const context = capture?.context ?? (visualizerContext = new AudioContext());
    source = capture?.source ?? context.createMediaStreamSource(stream);
    analyser = context.createAnalyser();
    analyser.fftSize = 1024;
    source.connect(analyser);
    connected = true;
    if (context.state === "suspended") context.resume().catch(() => {});

    const samples = new Float32Array(analyser.fftSize);
    const peaks = new Float32Array(54);
    let next = 0;
    timer = window.setInterval(() => {
      const ratio = window.devicePixelRatio || 1;
      const width = Math.max(1, Math.round(canvas.clientWidth * ratio));
      const height = Math.max(1, Math.round(canvas.clientHeight * ratio));
      if (canvas.width !== width) canvas.width = width;
      if (canvas.height !== height) canvas.height = height;
      const center = height / 2;
      const pitch = width / peaks.length;
      analyser.getFloatTimeDomainData(samples);
      let peak = 0;
      for (const sample of samples) peak = Math.max(peak, Math.abs(sample));
      peaks[next] = Math.min(1, peak);
      next = (next + 1) % peaks.length;

      drawing.clearRect(0, 0, canvas.width, canvas.height);
      drawing.strokeStyle = getComputedStyle(canvas).color;
      drawing.lineWidth = pitch * 0.48;
      drawing.lineCap = "round";
      drawing.beginPath();
      for (let index = 0; index < peaks.length; index += 1) {
        const level = peaks[(next + index) % peaks.length];
        const height = 1 + level ** 0.55 * Math.max(0, center - 7 * ratio);
        const x = pitch * (index + 0.5);
        drawing.moveTo(x, center - height);
        drawing.lineTo(x, center + height);
      }
      drawing.stroke();
    }, 75);
  } catch {
    // The input display is optional and must not prevent a recording.
    stop();
    return;
  }
  return stop;
}
