const invoke = window.__TAURI__?.core?.invoke;

const elements = {
  nightDesign: document.querySelector("#design-night"),
  blueDesign: document.querySelector("#design-blue"),
  folderPath: document.querySelector("#folder-path"),
  chooseFolderButton: document.querySelector("#choose-folder-button"),
  saveFormat: document.querySelector("#save-format"),
  formatHint: document.querySelector("#format-hint"),
  startButton: document.querySelector("#start-button"),
  stopButton: document.querySelector("#stop-button"),
  pendingActions: document.querySelector("#pending-actions"),
  retrySaveButton: document.querySelector("#retry-save-button"),
  discardButton: document.querySelector("#discard-button"),
  recordingStatus: document.querySelector("#recording-status"),
  recordingTime: document.querySelector("#recording-time"),
  recordingState: document.querySelector(".recording-state"),
  waveform: document.querySelector("#recording-waveform"),
  message: document.querySelector("#message"),
  refreshButton: document.querySelector("#refresh-button"),
  recordingsEmpty: document.querySelector("#recordings-empty"),
  recordingsList: document.querySelector("#recordings-list"),
  selectedFile: document.querySelector("#selected-file"),
  audioPlayer: document.querySelector("#audio-player"),
  currentTime: document.querySelector("#current-time"),
  duration: document.querySelector("#duration"),
  seekBar: document.querySelector("#seek-bar"),
  playButton: document.querySelector("#play-button"),
  pauseButton: document.querySelector("#pause-button"),
  playerStopButton: document.querySelector("#player-stop-button"),
};

let saveFolder = null;
let defaultFormat = "webm";
let mediaRecorder = null;
let mediaStream = null;
let recordingFormat = "webm";
let recordingState = "idle";
let recordingSession = null;
let audioContext = null;
let audioSource = null;
let audioProcessor = null;
let silentGain = null;
let mp3Encoder = null;
let mp3Chunks = [];
let recordingStartedAt = 0;
let recordingTimer = null;
let stopWaveform = null;
let currentAudioUrl = null;
let selectedFileName = null;
let playbackRequest = 0;

const TRANSFER_BYTES = 256 * 1024;
const MAX_RECORDING_BYTES = 1024 * 1024 * 1024;
const MAX_QUEUED_BYTES = 8 * 1024 * 1024;
const MP3_BATCH_BYTES = 16 * 1024;
const DESIGN_KEY = "studio-design";
let mp3BufferedBytes = 0;

function applyDesign(design) {
  const isBlue = design === "blue";
  document.documentElement.dataset.design = isBlue ? "blue" : "night";
  elements.nightDesign.setAttribute("aria-pressed", String(!isBlue));
  elements.blueDesign.setAttribute("aria-pressed", String(isBlue));
}

function restoreDesign() {
  let design = "night";
  try { design = window.localStorage.getItem(DESIGN_KEY); } catch {}
  applyDesign(design);
}

function setDesign(design) {
  applyDesign(design);
  try { window.localStorage.setItem(DESIGN_KEY, design); } catch {}
}

function showMessage(text, isError = false) {
  elements.message.textContent = text;
  elements.message.classList.toggle("error", isError);
  elements.message.hidden = false;
}

function hideMessage() {
  elements.message.hidden = true;
}

function errorText(error) {
  if (typeof error === "string") return error;
  return error?.message || String(error);
}

function formatClock(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) return "00:00";
  const minutes = Math.floor(seconds / 60);
  const remainingSeconds = Math.floor(seconds % 60);
  return `${String(minutes).padStart(2, "0")}:${String(remainingSeconds).padStart(2, "0")}`;
}

function formatFileSize(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatModifiedAt(epochSeconds) {
  return new Intl.DateTimeFormat("ja-JP", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(new Date(epochSeconds * 1000));
}

function createRecordingFileName(format) {
  const now = new Date();
  const date = [now.getFullYear(), now.getMonth() + 1, now.getDate()]
    .map((value, index) => String(value).padStart(index === 0 ? 4 : 2, "0"))
    .join("-");
  const time = [now.getHours(), now.getMinutes(), now.getSeconds()]
    .map((value) => String(value).padStart(2, "0"))
    .join("");
  return `recording_${date}_${time}_${String(now.getMilliseconds()).padStart(3, "0")}.${format}`;
}

function setRecordingState(state) {
  recordingState = state;
  elements.startButton.disabled = state !== "idle";
  elements.stopButton.disabled = state !== "recording";
  elements.chooseFolderButton.disabled = !["idle", "pending"].includes(state);
  elements.saveFormat.disabled = state !== "idle";
  elements.pendingActions.hidden = state !== "pending";
  elements.recordingState.classList.toggle("active", state === "recording");
  elements.recordingStatus.textContent = {
    idle: "待機中", starting: "マイクを準備中...", recording: "録音中",
    stopping: "録音を停止中...", saving: "保存中...", pending: "未保存の録音があります",
  }[state];
}

function updateFormatHint() {
  const label = defaultFormat === "mp3" ? "MP3" : "WebM";
  elements.formatHint.textContent = `録音停止後、${label}形式で自動保存されます。`;
}

function updateFolderDisplay() {
  elements.folderPath.textContent = saveFolder || "未設定";
}

function startRecordingTimer() {
  recordingStartedAt = Date.now();
  elements.recordingTime.textContent = "00:00";
  recordingTimer = window.setInterval(() => {
    elements.recordingTime.textContent = formatClock((Date.now() - recordingStartedAt) / 1000);
  }, 250);
}

function stopRecordingTimer() {
  window.clearInterval(recordingTimer);
  recordingTimer = null;
}

function startInputWaveform(stream) {
  const canvas = elements.waveform;
  const drawing = canvas.getContext?.("2d");
  if (!drawing || typeof AudioContext !== "function") return;

  let visualizerContext;
  let analyser;
  let source;
  let connected = false;
  let timer;
  stopWaveform = () => {
    window.clearInterval(timer);
    if (connected) {
      try { source.disconnect(analyser); } catch {}
    }
    visualizerContext?.close().catch(() => {});
    drawing.clearRect(0, 0, canvas.width, canvas.height);
  };
  try {
    // MP3 already has an input graph. For WebM open a separate, silent tap.
    const context = audioContext ?? (visualizerContext = new AudioContext());
    source = audioSource ?? context.createMediaStreamSource(stream);
    analyser = context.createAnalyser();
    analyser.fftSize = 1024;
    source.connect(analyser);
    connected = true;
    if (context.state === "suspended") context.resume().catch(() => {});

    const samples = new Float32Array(analyser.fftSize);
    const peaks = new Float32Array(54);
    let next = 0;
    const center = canvas.height / 2;
    const pitch = canvas.width / peaks.length;
    timer = window.setInterval(() => {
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
        const height = 1 + level ** 0.55 * (center - 7);
        const x = pitch * (index + 0.5);
        drawing.moveTo(x, center - height);
        drawing.lineTo(x, center + height);
      }
      drawing.stroke();
    }, 75);
  } catch {
    // The input display is optional and must not prevent a recording.
    stopWaveform();
    stopWaveform = null;
  }
}

function releaseMicrophone() {
  if (mediaStream) {
    mediaStream.getTracks().forEach((track) => track.stop());
  }
  mediaStream = null;
  stopWaveform?.();
  stopWaveform = null;
  if (audioProcessor) {
    audioProcessor.onaudioprocess = null;
    audioProcessor.disconnect();
  }
  audioSource?.disconnect();
  silentGain?.disconnect();
  audioContext?.close().catch(() => {});
  audioProcessor = null;
  audioSource = null;
  silentGain = null;
  audioContext = null;
  mp3Encoder = null;
}

function uploadChunks(session) {
  if (session.uploadPromise) return session.uploadPromise;
  session.uploadPromise = (async () => {
    while (session.chunks.length) {
      const chunk = session.chunks[0];
      const end = Math.min(chunk.position + TRANSFER_BYTES, chunk.blob.size);
      const data = await chunk.blob.slice(chunk.position, end).arrayBuffer();
      await invoke("append_recording", data, { headers: {
        "x-recording-id": String(session.id),
        "x-recording-offset": String(session.uploadedBytes),
      } });
      const size = end - chunk.position;
      session.uploadedBytes += size;
      session.queuedBytes -= size;
      chunk.position = end;
      if (end === chunk.blob.size) session.chunks.shift();
    }
  })().catch((error) => {
    session.uploadError = error;
    if (recordingState === "recording") stopRecording();
  }).finally(() => { session.uploadPromise = null; });
  return session.uploadPromise;
}

function queueRecordingChunk(blob) {
  const session = recordingSession;
  if (!session || !blob.size) return;
  if (session.totalBytes + blob.size > MAX_RECORDING_BYTES) {
    session.warning = "録音の容量上限（1 GiB）に達しました。上限を超えた音声は保存に含まれません。";
    stopRecording();
    return;
  }
  session.chunks.push({ blob, position: 0 });
  session.totalBytes += blob.size;
  session.queuedBytes += blob.size;
  if (!session.uploadError) void uploadChunks(session);
  if (session.queuedBytes >= MAX_QUEUED_BYTES || session.totalBytes >= MAX_RECORDING_BYTES - MAX_QUEUED_BYTES) {
    session.warning = "録音の容量または一時保存の待機量が上限に達したため、録音を停止しました。";
    stopRecording();
  }
}

function flushMp3Batch() {
  if (!mp3BufferedBytes) return;
  const blob = new Blob(mp3Chunks, { type: "audio/mpeg" });
  mp3Chunks = [];
  mp3BufferedBytes = 0;
  queueRecordingChunk(blob);
}

function floatToInt16(samples) {
  const output = new Int16Array(samples.length);
  for (let index = 0; index < samples.length; index += 1) {
    const value = Math.max(-1, Math.min(1, samples[index]));
    output[index] = value < 0 ? value * 0x8000 : value * 0x7fff;
  }
  return output;
}

function startMp3Encoder(stream) {
  if (!window.lamejs?.Mp3Encoder) {
    throw new Error("MP3エンコーダーを読み込めませんでした。");
  }

  audioContext = new AudioContext();
  audioSource = audioContext.createMediaStreamSource(stream);
  audioProcessor = audioContext.createScriptProcessor(4096, audioSource.channelCount, 1);
  silentGain = audioContext.createGain();
  silentGain.gain.value = 0;
  mp3Encoder = new window.lamejs.Mp3Encoder(1, audioContext.sampleRate, 128);
  mp3Chunks = [];
  mp3BufferedBytes = 0;

  audioProcessor.onaudioprocess = (event) => {
    if (recordingState !== "recording") return;
    try {
      const input = event.inputBuffer;
      const mono = new Float32Array(input.length);
      for (let channel = 0; channel < input.numberOfChannels; channel += 1) {
        const channelData = input.getChannelData(channel);
        for (let index = 0; index < channelData.length; index += 1) {
          mono[index] += channelData[index] / input.numberOfChannels;
        }
      }
      const encoded = mp3Encoder.encodeBuffer(floatToInt16(mono));
      if (encoded.length > 0) {
        mp3Chunks.push(new Uint8Array(encoded));
        mp3BufferedBytes += encoded.length;
        if (mp3BufferedBytes >= MP3_BATCH_BYTES) flushMp3Batch();
      }
    } catch (error) {
      recordingSession.warning = `MP3の変換を中断しました: ${errorText(error)}`;
      stopRecording();
    }
  };

  audioSource.connect(audioProcessor);
  audioProcessor.connect(silentGain);
  silentGain.connect(audioContext.destination);
}

async function chooseSaveFolder() {
  hideMessage();
  try {
    const selected = await invoke("choose_save_folder");
    if (selected) {
      resetPlayer();
      await invoke("close_recording");
      saveFolder = selected;
      updateFolderDisplay();
      showMessage("保存先フォルダを設定しました。");
      await refreshRecordings();
    }
    return selected;
  } catch (error) {
    showMessage(errorText(error), true);
    return null;
  }
}

async function startRecording() {
  if (recordingState !== "idle") return;
  // Lock before any asynchronous work, including the permission prompt.
  setRecordingState("starting");
  hideMessage();

  if (!navigator.mediaDevices?.getUserMedia || (defaultFormat === "webm" && typeof MediaRecorder === "undefined")) {
    showMessage("この環境ではマイク録音機能を利用できません。WindowsとWebView2を更新してください。", true);
    setRecordingState("idle");
    return;
  }

  try {
    recordingFormat = defaultFormat;
    const id = await invoke("begin_recording", { format: recordingFormat });
    recordingSession = {
      id, format: recordingFormat, fileName: createRecordingFileName(recordingFormat),
      chunks: [], queuedBytes: 0, totalBytes: 0, uploadedBytes: 0,
      uploadPromise: null, uploadError: null, sealed: false, warning: "",
    };
    mediaStream = await navigator.mediaDevices.getUserMedia({ audio: true });
    for (const track of mediaStream.getTracks()) {
      track.addEventListener("ended", () => {
        if (recordingState === "recording") {
          recordingSession.warning = "マイクの接続が切れたため、録音を停止しました。";
          stopRecording();
        }
      }, { once: true });
    }
    if (recordingFormat === "mp3") {
      startMp3Encoder(mediaStream);
    } else {
      const preferredMimeType = "audio/webm;codecs=opus";
      const options = MediaRecorder.isTypeSupported(preferredMimeType)
        ? { mimeType: preferredMimeType }
        : undefined;
      mediaRecorder = new MediaRecorder(mediaStream, options);
      mediaRecorder.addEventListener("dataavailable", (event) => {
        queueRecordingChunk(event.data);
      });
      mediaRecorder.addEventListener("stop", finishRecording, { once: true });
      mediaRecorder.addEventListener("error", (event) => {
        if (recordingSession) recordingSession.warning = `録音を中断しました: ${errorText(event.error || "マイクの録音エラー")}`;
        stopRecording();
      });
      mediaRecorder.start(1000);
    }
    setRecordingState("recording");
    startRecordingTimer();
    startInputWaveform(mediaStream);
  } catch (error) {
    releaseMicrophone();
    mediaRecorder = null;
    if (recordingSession) {
      try {
        await invoke("discard_recording", { id: recordingSession.id });
        recordingSession = null;
      } catch (discardError) {
        setRecordingState("pending");
        showMessage(`録音準備を中断しました。「録音を破棄」で一時データを削除してください: ${errorText(discardError)}`, true);
        return;
      }
    }
    setRecordingState("idle");
    const name = error?.name || "";
    if (name === "NotAllowedError" || name === "PermissionDeniedError") {
      showMessage("マイクへのアクセスが許可されませんでした。Windowsのマイク設定を確認してください。", true);
    } else if (name === "NotFoundError" || name === "DevicesNotFoundError") {
      showMessage("使用できるマイクが見つかりません。マイクの接続を確認してください。", true);
    } else {
      showMessage(`録音を開始できませんでした: ${errorText(error)}`, true);
    }
  }
}

function stopRecording() {
  if (recordingState !== "recording") return;
  setRecordingState("stopping");
  stopRecordingTimer();
  if (recordingFormat === "mp3") {
    // Stop callbacks before flushing the encoder; no more audio may enter the queue.
    if (audioProcessor) audioProcessor.onaudioprocess = null;
    try {
      const finalChunk = mp3Encoder?.flush();
      if (finalChunk?.length) {
        mp3Chunks.push(new Uint8Array(finalChunk));
        mp3BufferedBytes += finalChunk.length;
      }
    } catch (error) {
      recordingSession.warning = `MP3の末尾の変換に失敗しました: ${errorText(error)}`;
    }
    flushMp3Batch();
    releaseMicrophone();
    void finishRecording();
  } else {
    try {
      if (mediaRecorder?.state !== "inactive") mediaRecorder.stop();
    } catch (error) {
      recordingSession.warning = `録音停止時にエラーが発生しました: ${errorText(error)}`;
      void finishRecording();
    } finally {
      // Do not keep the microphone open during disk writes or folder selection.
      releaseMicrophone();
    }
  }
}

async function finishRecording() {
  if (!recordingSession || ["saving", "pending", "idle"].includes(recordingState)) return;
  stopRecordingTimer();
  releaseMicrophone();
  mediaRecorder = null;
  await savePendingRecording();
}

async function savePendingRecording() {
  const session = recordingSession;
  if (!session || recordingState === "saving") return;
  setRecordingState("saving");
  try {
    if (session.uploadPromise) await session.uploadPromise;
    if (session.uploadError) throw session.uploadError;
    await uploadChunks(session);
    if (session.uploadError) throw session.uploadError;
    if (!session.sealed) {
      await invoke("seal_recording", { id: session.id });
      session.sealed = true;
    }
    if (!saveFolder) {
      showMessage("保存先が未設定です。録音ファイルの保存先を選択してください。", true);
      const selected = await chooseSaveFolder();
      if (!selected) {
        setRecordingState("pending");
        showMessage("録音を保持しています。保存先を選択し、「再保存」を押してください。", true);
        return;
      }
    }

    const fileName = await invoke("save_recording", { id: session.id, fileName: session.fileName });
    recordingSession = null;
    setRecordingState("idle");
    showMessage(`${session.warning ? `${session.warning} ` : ""}${fileName} を保存しました。`, Boolean(session.warning));
    await refreshRecordings();
  } catch (error) {
    setRecordingState("pending");
    showMessage(`録音を保持しています。保存先や空き容量を確認して再保存してください: ${errorText(error)}`, true);
  }
}

async function retrySaveRecording() {
  if (recordingState !== "pending") return;
  recordingSession.uploadError = null;
  await savePendingRecording();
}

async function discardPendingRecording() {
  if (recordingState !== "pending" || !window.confirm("未保存の録音を破棄しますか？\nこの操作は元に戻せません。")) return;
  setRecordingState("saving");
  try {
    await invoke("discard_recording", { id: recordingSession.id });
    recordingSession = null;
    setRecordingState("idle");
    showMessage("未保存の録音を破棄しました。");
  } catch (error) {
    setRecordingState("pending");
    showMessage(errorText(error), true);
  }
}

async function refreshRecordings() {
  elements.recordingsList.replaceChildren();

  if (!saveFolder) {
    elements.recordingsEmpty.textContent = "保存先フォルダを設定してください。";
    elements.recordingsEmpty.hidden = false;
    return;
  }

  try {
    const files = await invoke("list_recordings");
    elements.recordingsEmpty.textContent = "保存済みの録音はありません。";
    elements.recordingsEmpty.hidden = files.length > 0;

    for (const file of files) {
      const item = document.createElement("li");
      item.className = "recording-item";
      item.classList.toggle("selected", file.name === selectedFileName);

      const type = document.createElement("span");
      type.className = "recording-type";
      type.textContent = file.name.toLowerCase().endsWith(".mp3") ? "MP3" : "WEBM";
      type.setAttribute("aria-hidden", "true");

      const info = document.createElement("div");
      info.className = "recording-info";
      const name = document.createElement("div");
      name.className = "recording-name";
      name.textContent = file.name;
      name.title = file.name;
      const meta = document.createElement("div");
      meta.className = "recording-meta";
      meta.textContent = `${formatModifiedAt(file.modifiedAt)} / ${formatFileSize(file.size)}`;
      info.append(name, meta);

      const selectButton = document.createElement("button");
      selectButton.className = "item-button";
      selectButton.type = "button";
      selectButton.textContent = "選択";
      selectButton.addEventListener("click", () => selectRecording(file.name));

      const deleteButton = document.createElement("button");
      deleteButton.className = "item-button delete";
      deleteButton.type = "button";
      deleteButton.textContent = "削除";
      deleteButton.addEventListener("click", () => deleteRecording(file.name));

      item.append(type, info, selectButton, deleteButton);
      elements.recordingsList.append(item);
    }
  } catch (error) {
    elements.recordingsEmpty.hidden = false;
    elements.recordingsEmpty.textContent = "一覧を読み込めませんでした。";
    showMessage(errorText(error), true);
  }
}

function resetPlayer() {
  playbackRequest += 1;
  elements.audioPlayer.pause();
  elements.audioPlayer.removeAttribute("src");
  elements.audioPlayer.load();
  currentAudioUrl = null;
  selectedFileName = null;
  elements.selectedFile.textContent = "ファイルが選択されていません";
  elements.selectedFile.title = "";
  elements.currentTime.textContent = "00:00";
  elements.duration.textContent = "00:00";
  elements.seekBar.value = "0";
  elements.seekBar.disabled = true;
  elements.playButton.disabled = true;
  elements.pauseButton.disabled = true;
  elements.playerStopButton.disabled = true;
}

async function selectRecording(fileName) {
  hideMessage();
  const request = ++playbackRequest;
  try {
    elements.selectedFile.textContent = "読み込み中...";
    const id = await invoke("open_recording", { fileName });
    if (request !== playbackRequest) return;
    currentAudioUrl = window.__TAURI__.core.convertFileSrc(String(id), "recording");
    selectedFileName = fileName;
    elements.audioPlayer.src = currentAudioUrl;
    elements.selectedFile.textContent = fileName;
    elements.selectedFile.title = fileName;
    elements.playButton.disabled = false;
    elements.pauseButton.disabled = false;
    elements.playerStopButton.disabled = false;
    elements.seekBar.disabled = false;
    await refreshRecordings();
  } catch (error) {
    if (request !== playbackRequest) return;
    resetPlayer();
    showMessage(errorText(error), true);
  }
}

async function deleteRecording(fileName) {
  const confirmed = window.confirm(`${fileName} を削除しますか？\nこの操作は元に戻せません。`);
  if (!confirmed) return;

  try {
    if (selectedFileName === fileName) {
      resetPlayer();
      await invoke("close_recording");
    }
    await invoke("delete_recording", { fileName });
    showMessage(`${fileName} を削除しました。`);
    await refreshRecordings();
  } catch (error) {
    showMessage(errorText(error), true);
  }
}

elements.nightDesign.addEventListener("click", () => setDesign("night"));
elements.blueDesign.addEventListener("click", () => setDesign("blue"));
elements.chooseFolderButton.addEventListener("click", chooseSaveFolder);
elements.saveFormat.addEventListener("change", async () => {
  const previousFormat = defaultFormat;
  defaultFormat = elements.saveFormat.value;
  updateFormatHint();
  try {
    await invoke("set_default_format", { format: defaultFormat });
    showMessage(`既定の保存形式を${defaultFormat === "mp3" ? "MP3" : "WebM"}に設定しました。`);
  } catch (error) {
    defaultFormat = previousFormat;
    elements.saveFormat.value = defaultFormat;
    updateFormatHint();
    showMessage(errorText(error), true);
  }
});
elements.startButton.addEventListener("click", startRecording);
elements.stopButton.addEventListener("click", stopRecording);
elements.retrySaveButton.addEventListener("click", retrySaveRecording);
elements.discardButton.addEventListener("click", discardPendingRecording);
elements.refreshButton.addEventListener("click", refreshRecordings);
elements.playButton.addEventListener("click", () => elements.audioPlayer.play().catch((error) => showMessage(`再生できませんでした: ${errorText(error)}`, true)));
elements.pauseButton.addEventListener("click", () => elements.audioPlayer.pause());
elements.playerStopButton.addEventListener("click", () => {
  elements.audioPlayer.pause();
  elements.audioPlayer.currentTime = 0;
});
elements.seekBar.addEventListener("input", () => {
  if (Number.isFinite(elements.audioPlayer.duration)) {
    elements.audioPlayer.currentTime = (Number(elements.seekBar.value) / 100) * elements.audioPlayer.duration;
  }
});
elements.audioPlayer.addEventListener("loadedmetadata", () => {
  elements.duration.textContent = formatClock(elements.audioPlayer.duration);
});
elements.audioPlayer.addEventListener("timeupdate", () => {
  elements.currentTime.textContent = formatClock(elements.audioPlayer.currentTime);
  if (Number.isFinite(elements.audioPlayer.duration) && elements.audioPlayer.duration > 0) {
    elements.seekBar.value = String((elements.audioPlayer.currentTime / elements.audioPlayer.duration) * 100);
  }
});
elements.audioPlayer.addEventListener("ended", () => {
  elements.audioPlayer.currentTime = 0;
});

async function initialize() {
  restoreDesign();
  setRecordingState("idle");
  if (!invoke) {
    showMessage("この画面はTauriアプリ内で実行してください。", true);
    elements.startButton.disabled = true;
    elements.chooseFolderButton.disabled = true;
    return;
  }
  try {
    await window.__TAURI__.event.listen("confirm-close", async () => {
      if (window.confirm("録音中または未保存の録音があります。\n保存せずに終了しますか？")) {
        try { await invoke("close_app"); }
        catch (error) { showMessage(errorText(error), true); }
      }
    });
    [saveFolder, defaultFormat] = await Promise.all([
      invoke("get_save_folder"),
      invoke("get_default_format"),
    ]);
    elements.saveFormat.value = defaultFormat;
    updateFormatHint();
    updateFolderDisplay();
    await refreshRecordings();
  } catch (error) {
    showMessage(errorText(error), true);
  }
}

initialize();
