export function webmMimeType(Recorder) {
  if (typeof Recorder?.isTypeSupported !== "function") return null;
  return ["audio/webm;codecs=opus", "audio/webm"].find((type) => Recorder.isTypeSupported(type)) ?? null;
}

export function isWebmAudio(type) {
  return /^audio\/webm(?:\s*;|$)/i.test(String(type).trim());
}

export const MAX_RECORDING_BYTES = 1024 * 1024 * 1024;
export const MAX_QUEUED_BYTES = 8 * 1024 * 1024;
const TRANSFER_BYTES = 256 * 1024;

export function newRecordingSession(id, format, fileName) {
  return {
    id, format, fileName, chunks: [], queuedBytes: 0, totalBytes: 0, uploadedBytes: 0,
    uploadPromise: null, uploadError: null, sealed: false, warning: "",
  };
}

export function uploadRecordingChunks(session, invoke, onFailure) {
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
    onFailure();
  }).finally(() => { session.uploadPromise = null; });
  return session.uploadPromise;
}
