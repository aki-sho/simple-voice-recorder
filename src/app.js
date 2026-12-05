import { createMp3Capture } from "./mp3-capture.js";
import { isWebmAudio, webmMimeType, newRecordingSession, uploadRecordingChunks, MAX_RECORDING_BYTES, MAX_QUEUED_BYTES } from "./recording.js";
import { inputWaveform } from "./waveform.js";
import { createPlaybackQueue, uniqueFiles } from "./playback.js";

let language = navigator.language?.startsWith("ja") ? "ja" : "en";
try { language = window.localStorage.getItem("language") || language; } catch {}
const t = (ja, en) => language === "ja" ? ja : en;
const staticLabels = [];

function changeLanguage(value) {
  language = value === "ja" ? "ja" : "en";
  document.documentElement.lang = language;
  for (const { node, attribute, ja, en } of staticLabels) {
    if (attribute) node.setAttribute(attribute, t(ja, en));
    else node.textContent = t(ja, en);
  }
  setRecordingState(recordingState);
  updateFormatHint();
  updateFolderDisplay();
  if (!selectedFileName) elements.selectedFile.textContent = t("ファイルが選択されていません", "No file selected");
}

const invoke = window.__TAURI__?.core?.invoke;
const changePlayback = createPlaybackQueue(invoke);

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
let mp3Capture = null;
let recordingStartedAt = 0;
let recordingTimer = null;
let stopWaveform = null;
let selectedFileName = null;
let listRequest = 0;
let choosingFolder = false;
let settingsUnavailable = false;
let startupRetry = false;

const DESIGN_KEY = "studio-design";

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
  return new Intl.DateTimeFormat(t("ja-JP", "en"), {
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
  elements.retrySaveButton.disabled = Boolean(recordingSession?.problem);
  elements.refreshButton.disabled = state === "initializing";
  elements.recordingState.classList.toggle("active", state === "recording");
  elements.recordingStatus.textContent = {
    idle: t("待機中", "Ready"), initializing: t("設定と録音を確認中…", "Checking settings and recordings…"),
    "startup-error": t("読み込みを再試行できます", "Reading can be retried"),
    starting: t("マイクを準備中...", "Preparing microphone..."), recording: t("録音中", "Recording"),
    stopping: t("録音を停止中...", "Stopping..."), saving: t("保存中...", "Saving..."), pending: t("未保存の録音があります", "Unsaved recording available"),
  }[state];
}

function updateFormatHint() {
  const label = defaultFormat === "mp3" ? "MP3" : "WebM";
  elements.formatHint.textContent = t(`録音停止後、${label}形式で自動保存されます。`, `Records in ${label} and saves when capture stops.`);
}

function updateFolderDisplay() {
  elements.folderPath.textContent = recordingSession?.recoveryFolder || saveFolder || t("未設定", "Not selected");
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

function releaseMicrophone() {
  mediaStream?.getTracks().forEach((track) => track.stop());
  mediaStream = null;
  stopWaveform?.();
  stopWaveform = null;
  mp3Capture?.close();
  mp3Capture = null;
}

function uploadChunks(session) {
  return uploadRecordingChunks(session, invoke, () => {
    if (recordingState === "recording") void stopRecording();
  });
}

function queueRecordingChunk(blob) {
  const session = recordingSession;
  if (!session || !blob.size) return;
  const byteLimit = session.format === "mp3" ? (MAX_RECORDING_BYTES - 65536) * 6 : MAX_RECORDING_BYTES;
  if (session.totalBytes + blob.size > byteLimit ||
      (session.queuedBytes > 0 && session.queuedBytes + blob.size > MAX_QUEUED_BYTES)) {
    session.warning = t("録音容量（1 GiB）または書き込み待ちの上限に達しました。超過した音声は保存に含まれません。", "The 1 GiB recording or write queue limit was reached. Excess audio is missing.");
    stopRecording();
    return;
  }
  session.chunks.push({ blob, position: 0 });
  session.totalBytes += blob.size;
  session.queuedBytes += blob.size;
  if (!session.uploadError) void uploadChunks(session);
  if (session.queuedBytes >= MAX_QUEUED_BYTES || session.totalBytes >= byteLimit - MAX_QUEUED_BYTES) {
    session.warning = t("録音の容量または一時保存の待機量が上限に達したため、録音を停止しました。", "Recording stopped because the size or write queue limit was reached.");
    stopRecording();
  }
}

async function chooseSaveFolder() {
  if (choosingFolder) return null;
  choosingFolder = true;
  hideMessage();
  try {
    const session = recordingSession?.recovered && (settingsUnavailable || recordingSession.recoveryFolder) ? recordingSession : null;
    const selected = await invoke("choose_save_folder", session ? { language, recoveryId: session.id } : { language });
    if (selected && session) {
      if (recordingSession !== session) return null;
      session.recoveryFolder = selected;
      updateFolderDisplay();
      showMessage(t("復元する録音の保存先を選択しました。設定ファイルは変更していません。", "Recovery destination selected. The settings file was kept."));
      return selected;
    }
    if (selected) {
      resetPlayer();
      saveFolder = selected;
      await changePlayback(null, null, (error) => showMessage(errorText(error), true));
      updateFolderDisplay();
      showMessage(t("保存先フォルダを設定しました。", "Save folder updated."));
      await refreshRecordings();
    }
    return selected;
  } catch (error) {
    showMessage(errorText(error), true);
    return null;
  } finally {
    choosingFolder = false;
  }
}

async function startRecording() {
  if (recordingState !== "idle") return;
  // Lock before any asynchronous work, including the permission prompt.
  setRecordingState("starting");
  hideMessage();

  const mimeType = defaultFormat === "webm" ? webmMimeType(globalThis.MediaRecorder) : null;
  if (!navigator.mediaDevices?.getUserMedia || (defaultFormat === "webm" && !mimeType)) {
    showMessage(t("この環境ではマイク録音機能を利用できません。WindowsとWebView2を更新してください。", "WebM recording or microphone access is unavailable. Update Windows and WebView2."), true);
    setRecordingState("idle");
    return;
  }

  try {
    recordingFormat = defaultFormat;
    const id = await invoke("begin_recording", { format: recordingFormat });
    recordingSession = newRecordingSession(id, recordingFormat, createRecordingFileName(recordingFormat));
    const session = recordingSession;
    mediaStream = await navigator.mediaDevices.getUserMedia({ audio: true });
    for (const track of mediaStream.getTracks()) {
      track.addEventListener("ended", () => {
        if (recordingSession === session && recordingState === "recording") {
          recordingSession.warning = t("マイクの接続が切れたため、録音を停止しました。", "The microphone disconnected. Recording stopped.");
          stopRecording();
        }
      }, { once: true });
    }
    if (recordingFormat === "mp3") {
      mp3Capture = await createMp3Capture(mediaStream, (blob) => {
        if (recordingSession === session) queueRecordingChunk(blob);
      }, (error) => {
        if (recordingSession !== session) return;
        session.warning = t(`MP3変換を中断しました: ${errorText(error)}`, `MP3 encoding stopped: ${errorText(error)}`);
        void stopRecording();
      });
    } else {
      mediaRecorder = new MediaRecorder(mediaStream, { mimeType });
      mediaRecorder.addEventListener("dataavailable", (event) => {
        if (recordingSession !== session || !event.data.size || session.invalidFormat) return;
        if (!isWebmAudio(event.data.type)) {
          session.invalidFormat = true;
          session.warning = t("録音データの実際の形式がWebMと一致しません。", "The recorded audio does not match WebM.");
          void stopRecording();
          return;
        }
        queueRecordingChunk(event.data);
      });
      mediaRecorder.addEventListener("stop", finishRecording, { once: true });
      mediaRecorder.addEventListener("error", (event) => {
        if (recordingSession) recordingSession.warning = t(`録音を中断しました: ${errorText(event.error || "マイクの録音エラー")}`, `Recording was interrupted: ${errorText(event.error || "Microphone error")}`);
        stopRecording();
      });
      if (!isWebmAudio(mediaRecorder.mimeType)) {
        throw new Error(t("このマイクはWebM形式で録音できません。", "The recorder cannot produce WebM audio."));
      }
      mediaRecorder.start(1000);
    }
    setRecordingState("recording");
    startRecordingTimer();
    stopWaveform = inputWaveform(elements.waveform, mediaStream, mp3Capture);
    if (mediaStream.getTracks().every((track) => track.readyState === "ended")) {
      session.warning = t("マイクの接続が切れたため、録音を停止しました。", "The microphone disconnected. Recording stopped.");
      void stopRecording();
    }
  } catch (error) {
    releaseMicrophone();
    mediaRecorder = null;
    if (recordingSession) {
      try {
        await invoke("discard_recording", { id: recordingSession.id });
        recordingSession = null;
      } catch (discardError) {
        setRecordingState("pending");
        showMessage(t(`録音準備を中断しました。「録音を破棄」で一時データを削除してください: ${errorText(discardError)}`, `Recording setup failed. Use Discard recording to remove temporary data: ${errorText(discardError)}`), true);
        return;
      }
    }
    setRecordingState("idle");
    const name = error?.name || "";
    if (name === "NotAllowedError" || name === "PermissionDeniedError") {
      showMessage(t("マイクへのアクセスが許可されませんでした。Windowsのマイク設定を確認してください。", "Microphone access was denied. Check Windows microphone privacy settings."), true);
    } else if (name === "NotFoundError" || name === "DevicesNotFoundError") {
      showMessage(t("使用できるマイクが見つかりません。マイクの接続を確認してください。", "No microphone found. Check your microphone connection."), true);
    } else if (errorText(error).includes("mp3_encoder_unavailable")) {
      showMessage(t("Windows の MP3 エンコーダーを利用できません。Windows N ではメディア機能パックを追加して再起動するか、WebM を選択してください。", "The Windows MP3 encoder is unavailable. On Windows N, install the Media Feature Pack and restart, or choose WebM."), true);
    } else {
      showMessage(t(`録音を開始できませんでした: ${errorText(error)}`, `Could not start recording: ${errorText(error)}`), true);
    }
  }
}

async function stopRecording() {
  if (recordingState !== "recording") return;
  setRecordingState("stopping");
  stopRecordingTimer();
  if (recordingFormat === "mp3") {
    try {
      await mp3Capture?.finish();
    } catch (error) {
      recordingSession.warning = errorText(error);
    } finally {
      releaseMicrophone();
    }
    await finishRecording();
  } else {
    try {
      if (mediaRecorder && mediaRecorder.state !== "inactive") mediaRecorder.stop();
    } catch (error) {
      recordingSession.warning = t(`録音停止時にエラーが発生しました: ${errorText(error)}`, `An error occurred while stopping the recording: ${errorText(error)}`);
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
    if (session.problem || (session.invalidFormat && !session.totalBytes)) {
      session.problem ||= session.warning;
      throw new Error(session.problem);
    }
    if (session.uploadPromise) await session.uploadPromise;
    if (session.uploadError) throw session.uploadError;
    await uploadChunks(session);
    if (session.uploadError) throw session.uploadError;
    if (!session.sealed) {
      await invoke("seal_recording", { id: session.id });
      session.sealed = true;
    }
    if (!saveFolder && !session.recoveryFolder) {
      showMessage(t("保存先が未設定です。録音ファイルの保存先を選択してください。", "Choose a folder for your recording."), true);
      const selected = await chooseSaveFolder();
      if (!selected) {
        setRecordingState("pending");
        showMessage(t("録音を保持しています。保存先を選択し、「再保存」を押してください。", "Recording retained. Choose a folder, then select Save recording."), true);
        return;
      }
    }

    const saved = await invoke("save_recording", { id: session.id, fileName: session.fileName });
    recordingSession = null;
    setRecordingState(startupRetry ? "startup-error" : "idle");
    updateFolderDisplay();
    const warning = [session.warning, saved.warning].filter(Boolean).join(" ");
    showMessage(t(`${warning ? `${warning} ` : ""}${saved.name} を保存しました。`, `${warning ? `${warning} ` : ""}Saved ${saved.name}.`), Boolean(warning));
    await refreshRecordings();
  } catch (error) {
    setRecordingState("pending");
    if (errorText(error).includes("mp3_encoder_interrupted")) {
      session.chunks.length = 0;
      session.queuedBytes = 0;
      session.warning = t("MP3 エンコードが中断されました。末尾の未変換部分は含まれません。", "MP3 encoding stopped. The unencoded end of the recording is missing.");
      showMessage(t(`${session.warning} 保存可能な部分を「再保存」で保存できます。`, `${session.warning} Select Save recording to try saving the captured portion.`), true);
    } else {
      showMessage(t(`録音を保持しています。保存先や空き容量を確認して再保存してください: ${errorText(error)}`, `Recording retained. Check the destination and disk space, then try saving again: ${errorText(error)}`), true);
    }
  }
}

async function retrySaveRecording() {
  if (recordingState !== "pending" || recordingSession.problem) return;
  recordingSession.uploadError = null;
  await savePendingRecording();
}

async function discardPendingRecording() {
  if (recordingState !== "pending" || !window.confirm(t("未保存の録音を破棄しますか？\nこの操作は元に戻せません。", "Discard the unsaved recording?\nThis cannot be undone."))) return;
  setRecordingState("saving");
  try {
    await invoke("discard_recording", { id: recordingSession.id });
    recordingSession = null;
    setRecordingState(startupRetry ? "startup-error" : "idle");
    updateFolderDisplay();
    showMessage(t("未保存の録音を破棄しました。", "Unsaved recording discarded."));
  } catch (error) {
    setRecordingState("pending");
    showMessage(errorText(error), true);
  }
}

async function refreshRecordings() {
  const request = ++listRequest;
  const folder = saveFolder;
  if (!folder) {
    elements.recordingsList.replaceChildren();
    elements.recordingsEmpty.textContent = t("保存先フォルダを設定してください。", "Choose a save folder.");
    elements.recordingsEmpty.hidden = false;
    return;
  }

  try {
    const files = uniqueFiles(await invoke("list_recordings"));
    if (request !== listRequest || folder !== saveFolder) return;
    const items = [];
    elements.recordingsEmpty.textContent = t("保存済みの録音はありません。", "No recordings saved.");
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
      selectButton.textContent = t("選択", "Select");
      selectButton.setAttribute("aria-label", t(`${file.name} を選択`, `Select ${file.name}`));
      selectButton.addEventListener("click", () => selectRecording(file.name));

      item.append(type, info, selectButton);
      if (file.owned) {
        const deleteButton = document.createElement("button");
        deleteButton.className = "item-button delete";
        deleteButton.type = "button";
        deleteButton.textContent = t("削除", "Delete");
        deleteButton.setAttribute("aria-label", t(`${file.name} を削除`, `Delete ${file.name}`));
        deleteButton.addEventListener("click", () => deleteRecording(file.name, folder));
        item.append(deleteButton);
      } else {
        meta.textContent += t(" · 外部または旧版", " · External or legacy");
      }
      item.dataset.recording = file.name;
      items.push(item);
    }
    elements.recordingsList.replaceChildren(...items);
  } catch (error) {
    if (request !== listRequest || folder !== saveFolder) return;
    elements.recordingsList.replaceChildren();
    elements.recordingsEmpty.hidden = false;
    elements.recordingsEmpty.textContent = t("一覧を読み込めませんでした。", "Could not load the recording list.");
    showMessage(errorText(error), true);
  }
}

function resetPlayer() {
  elements.audioPlayer.pause();
  elements.audioPlayer.removeAttribute("src");
  elements.audioPlayer.load();
  selectedFileName = null;
  elements.selectedFile.textContent = t("ファイルが選択されていません", "No file selected");
  elements.selectedFile.title = "";
  elements.currentTime.textContent = "00:00";
  elements.duration.textContent = "00:00";
  elements.seekBar.value = "0";
  elements.seekBar.disabled = true;
  elements.playButton.disabled = true;
  elements.pauseButton.disabled = true;
  elements.playerStopButton.disabled = true;
}

function selectRecording(fileName) {
  hideMessage();
  resetPlayer();
  elements.selectedFile.textContent = t("読み込み中...", "Loading...");
  return changePlayback(fileName, (id) => {
    selectedFileName = fileName;
    elements.audioPlayer.src = window.__TAURI__.core.convertFileSrc(String(id), "recording");
    elements.selectedFile.textContent = fileName;
    elements.selectedFile.title = fileName;
    elements.playButton.disabled = false;
    elements.pauseButton.disabled = false;
    elements.playerStopButton.disabled = false;
    elements.seekBar.disabled = false;
    for (const item of elements.recordingsList.children) {
      item.classList.toggle("selected", item.dataset.recording === fileName);
    }
  }, (error) => {
    resetPlayer();
    showMessage(errorText(error), true);
  });
}

async function deleteRecording(fileName, folder) {
  if (folder !== saveFolder) return;
  const confirmed = window.confirm(t(`${fileName} を削除しますか？\nこの操作は元に戻せません。`, `Delete ${fileName}?\nThis cannot be undone.`));
  if (!confirmed) return;

  try {
    if (!selectedFileName || selectedFileName === fileName) {
      resetPlayer();
      await changePlayback(null, null, (error) => showMessage(errorText(error), true));
    }
    await invoke("delete_recording", { fileName, expectedFolder: folder });
    showMessage(t(`${fileName} を削除しました。`, `Deleted ${fileName}.`));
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
  elements.saveFormat.disabled = true;
  defaultFormat = elements.saveFormat.value;
  updateFormatHint();
  try {
    await invoke("set_default_format", { format: defaultFormat });
    showMessage(t(`既定の保存形式を${defaultFormat === "mp3" ? "MP3" : "WebM"}に設定しました。`, `Default format set to ${defaultFormat === "mp3" ? "MP3" : "WebM"}.`));
  } catch (error) {
    defaultFormat = previousFormat;
    elements.saveFormat.value = defaultFormat;
    updateFormatHint();
    showMessage(errorText(error), true);
  } finally {
    elements.saveFormat.disabled = recordingState !== "idle";
  }
});
elements.startButton.addEventListener("click", startRecording);
elements.stopButton.addEventListener("click", stopRecording);
elements.retrySaveButton.addEventListener("click", retrySaveRecording);
elements.discardButton.addEventListener("click", discardPendingRecording);
elements.refreshButton.addEventListener("click", () => {
  if (startupRetry && ["startup-error", "pending"].includes(recordingState) && !choosingFolder) {
    return loadStartupData();
  }
  return refreshRecordings();
});
elements.playButton.addEventListener("click", async () => {
  const source = elements.audioPlayer.src;
  try { await elements.audioPlayer.play(); }
  catch (error) {
    if (source === elements.audioPlayer.src) showMessage(t(`再生できませんでした: ${errorText(error)}`, `Playback failed: ${errorText(error)}`), true);
  }
});
elements.audioPlayer.addEventListener("error", () => {
  if (selectedFileName && elements.audioPlayer.error) {
    showMessage(t("録音を再生できません。ファイル形式と破損の有無を確認してください。", "Could not play this recording. Check its format and integrity."), true);
  }
});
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
  for (const node of document.querySelectorAll("[data-en], [data-en-aria]")) {
    if (node.dataset.en) staticLabels.push({ node, ja: node.textContent, en: node.dataset.en });
    if (node.dataset.enAria) {
      staticLabels.push({ node, attribute: "aria-label", ja: node.getAttribute("aria-label"), en: node.dataset.enAria });
    }
  }
  const selector = document.querySelector("#language");
  selector.value = language;
  selector.addEventListener("change", () => {
    changeLanguage(selector.value);
    try { window.localStorage.setItem("language", language); } catch {}
    void refreshRecordings();
  });
  changeLanguage(language);
  restoreDesign();
  setRecordingState("initializing");
  if (!invoke) {
    showMessage(t("この画面はTauriアプリ内で実行してください。", "Open this screen in the desktop app."), true);
    setRecordingState("startup-error");
    elements.refreshButton.disabled = true;
    return;
  }
  document.querySelector("#export-legal").addEventListener("click", async () => {
    try {
      if (await invoke("export_legal")) showMessage(t("ライセンス文書を保存しました。", "License documents saved."));
    } catch (error) { showMessage(errorText(error), true); }
  });
  try {
    await window.__TAURI__.event.listen("confirm-close", async () => {
      if (["starting", "stopping", "saving"].includes(recordingState)) {
        showMessage(t("現在の処理の完了を待ってから終了してください。", "Wait for the current operation before closing the app."), true);
        return;
      }
      if (window.confirm(t("未保存の録音があります。終了後、次回起動時にディスクに記録済みの部分を復元できます。終了しますか？", "An unsaved recording is available. On restart, the app will check the data written to disk. Close the app?"))) {
        if (recordingState === "recording") {
          await stopRecording();
          while (["stopping", "saving"].includes(recordingState)) {
            await new Promise((resolve) => setTimeout(resolve, 100));
          }
        }
        try { await invoke("close_app"); }
        catch (error) { showMessage(errorText(error), true); }
      }
    });
  } catch (error) {
    await loadStartupData(errorText(error));
    return;
  }
  await loadStartupData();
}

async function loadStartupData(eventError) {
  setRecordingState("initializing");
  const [settingsResult, recordingResult] = await Promise.allSettled([
    Promise.resolve().then(() => invoke("get_settings")),
    Promise.resolve().then(() => invoke("recover_recording")),
  ]);
  const notices = [];
  if (eventError) notices.push(eventError);
  settingsUnavailable = settingsResult.status === "rejected";
  startupRetry = settingsUnavailable || recordingResult.status === "rejected";
  if (settingsUnavailable) {
    saveFolder = null;
    notices.push(t("設定を読み込めません。設定ファイルは保持されています。「一覧を更新」で再試行できます。", "Could not load settings. The settings file was kept. Select Refresh list to retry."), errorText(settingsResult.reason));
  } else {
    const settings = settingsResult.value;
    saveFolder = settings.saveFolder;
    defaultFormat = settings.defaultFormat ?? "webm";
    if (settings.recovery) {
      notices.push(settings.recovery === "backup"
        ? t("設定の破損を検出し、前回のバックアップから復元しました。保存先と形式を確認してください。", "Damaged settings were recovered from the last backup. Check your save folder and recording format.")
        : t("設定の破損を検出し、初期設定に戻しました。保存先と形式を設定してください。", "Damaged settings were reset. Choose a save folder and recording format."));
    }
  }
  if (recordingResult.status === "rejected") {
    notices.push(t("未保存録音を確認できません。「一覧を更新」で再試行してください。", "Could not check for unsaved recordings. Select Refresh list to retry."), errorText(recordingResult.reason));
  } else {
    const pending = recordingResult.value;
    if (!pending) {
      recordingSession = null;
    } else {
      const session = recordingSession?.id === pending.id ? recordingSession
        : newRecordingSession(pending.id, pending.format, createRecordingFileName(pending.format));
      session.recovered = true;
      session.sealed = !pending.interrupted;
      session.problem = pending.problem;
      session.warning = [pending.notice, pending.trimmedBytes
        ? t(`録音末尾の ${formatFileSize(pending.trimmedBytes)} を除き、確認できた部分を保存します。`, `Saving the verified portion. The last ${formatFileSize(pending.trimmedBytes)} will be omitted.`)
        : pending.interrupted
          ? t("異常終了前にディスクへ記録された部分を保存します。", "Saving the portion written to disk before the interruption.")
          : ""].filter(Boolean).join(" ");
      recordingSession = session;
      notices.push(pending.problem
        ? t(`未保存の録音を復元できません。元の一時データは保持されています: ${pending.problem}`, `The recording cannot be recovered. The original temporary data is retained: ${pending.problem}`)
        : t(`前回の未保存録音（${formatFileSize(pending.length)}）があります。「再保存」または「録音を破棄」を選んでください。`, `An unsaved recording (${formatFileSize(pending.length)}) is available. Choose Save recording or Discard recording.`), session.warning);
    }
  }
  setRecordingState(recordingSession ? "pending" : startupRetry ? "startup-error" : "idle");
  elements.saveFormat.value = defaultFormat;
  updateFormatHint();
  updateFolderDisplay();
  if (notices.some(Boolean)) showMessage(notices.filter(Boolean).join(" "), Boolean(startupRetry || eventError || settingsResult.value?.recovery || recordingSession?.problem));
  else hideMessage();
  await refreshRecordings();
}

initialize();
