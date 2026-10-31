const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { resolve } = require("node:path");
const { test } = require("node:test");
const vm = require("node:vm");

const source = readFileSync(resolve(__dirname, "../src/app.js"), "utf8")
  .replace(/initialize\(\);\s*$/, "");

function deferred() {
  let resolve;
  const promise = new Promise((done) => { resolve = done; });
  return { promise, resolve };
}

function harness(options = {}) {
  const nodes = new Map();
  const calls = [];
  const recorders = [];
  const tracks = [];
  const stored = [];
  let microphoneRequests = 0;
  let saveFailures = options.saveFailures || 0;
  let appendFailures = options.appendFailures || 0;
  let written = 0;
  let saveCount = 0;
  let discarded = false;
  const node = (selector) => {
    if (!nodes.has(selector)) nodes.set(selector, {
      classList: { toggle() {} }, disabled: false, hidden: false,
      addEventListener() {}, replaceChildren() {}, append() {},
      removeAttribute() {}, pause() {}, load() {}, play: async () => {},
    });
    return nodes.get(selector);
  };
  const stream = () => {
    const track = { stopped: false, addEventListener() {}, stop() { this.stopped = true; } };
    tracks.push(track);
    return { getTracks: () => [track] };
  };
  const invoke = async (command, args, ipcOptions) => {
    calls.push({ command, args, ipcOptions });
    switch (command) {
      case "begin_recording": return 1;
      case "append_recording": {
        if (options.appendGate) await options.appendGate.promise;
        if (appendFailures-- > 0) throw new Error("disk full");
        assert.ok(args instanceof ArrayBuffer, "audio must use binary IPC");
        assert.ok(args.byteLength <= 256 * 1024);
        const offset = Number(ipcOptions.headers["x-recording-offset"]);
        assert.equal(offset, written);
        written += args.byteLength;
        stored.push(Buffer.from(args));
        return;
      }
      case "seal_recording": assert.ok(written > 0); return;
      case "save_recording":
        if (saveFailures-- > 0) throw new Error("destination unavailable");
        saveCount += 1;
        return args.fileName;
      case "choose_save_folder": return options.chooseFolder ?? null;
      case "discard_recording": discarded = true; return;
      case "list_recordings": return [];
      case "open_recording": return 7;
      case "close_recording": return;
      default: throw new Error(`unexpected command: ${command}`);
    }
  };
  class Recorder {
    static isTypeSupported() { return true; }
    constructor() { this.state = "inactive"; this.events = new Map(); recorders.push(this); }
    addEventListener(event, listener) {
      if (!this.events.has(event)) this.events.set(event, []);
      this.events.get(event).push(listener);
    }
    emit(event, args = {}) { for (const listener of this.events.get(event) || []) listener(args); }
    start() { this.state = "recording"; }
    stop() {
      this.state = "inactive";
      queueMicrotask(() => {
        this.emit("dataavailable", { data: new Blob([options.finalBytes ?? "last"]) });
        this.emit("stop");
      });
    }
  }
  class AudioContext {
    sampleRate = 48000;
    destination = {};
    createMediaStreamSource() { return { channelCount: 1, connect() {}, disconnect() {} }; }
    createScriptProcessor() { return { connect() {}, disconnect() {} }; }
    createGain() { return { gain: {}, connect() {}, disconnect() {} }; }
    close() { return Promise.resolve(); }
  }
  const context = vm.createContext({
    document: { querySelector: node, createElement: () => node(Symbol()) },
    window: {
      __TAURI__: { core: { invoke, convertFileSrc: (id, scheme) => `http://${scheme}.localhost/${id}` } },
      lamejs: options.mp3 ? { Mp3Encoder: class { flush() { return new Uint8Array([1, 2, 3]); } } } : undefined,
      confirm: () => true, setInterval: () => 1, clearInterval() {},
    },
    navigator: { mediaDevices: { async getUserMedia() {
      microphoneRequests += 1;
      if (options.microphoneGate) await options.microphoneGate.promise;
      if (options.microphoneError) throw options.microphoneError;
      return stream();
    } } },
    MediaRecorder: Recorder, AudioContext, Uint8Array, Int16Array, Float32Array,
    Blob, ArrayBuffer, Date, Intl, URL,
  });
  vm.runInContext(source, context);
  const run = (code) => vm.runInContext(code, context);
  run('saveFolder = "test"; setRecordingState("idle");');
  return {
    run, node, calls, recorders, tracks,
    bytes: () => Buffer.concat(stored),
    microphoneRequests: () => microphoneRequests,
    saveCount: () => saveCount,
    discarded: () => discarded,
    async settled(expected) {
      for (let attempt = 0; attempt < 100; attempt += 1) {
        if (run("recordingState") === expected) return;
        await new Promise(setImmediate);
      }
      assert.equal(run("recordingState"), expected);
    },
  };
}

test("double click during microphone permission creates one stream and stops it before saving", async () => {
  const gate = deferred();
  const app = harness({ microphoneGate: gate, saveFailures: 1 });
  const first = app.run("startRecording()");
  await app.run("startRecording()");
  assert.equal(app.node("#start-button").disabled, true);
  gate.resolve();
  await first;
  assert.equal(app.microphoneRequests(), 1);
  assert.equal(app.recorders.length, 1);
  app.run("stopRecording()");
  assert.ok(app.tracks.every((track) => track.stopped));
  await app.settled("pending");
});

test("save failure retains audio, blocks another recording, and permits a successful retry", async () => {
  const app = harness({ saveFailures: 1 });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: new Blob(["first"]) });
  app.run("stopRecording()");
  await app.settled("pending");
  assert.equal(app.discarded(), false);
  assert.equal(app.node("#pending-actions").hidden, false);
  await app.run("startRecording()");
  assert.equal(app.microphoneRequests(), 1);
  await app.run("retrySaveRecording()");
  assert.equal(app.run("recordingState"), "idle");
  assert.equal(app.bytes().toString(), "firstlast");
  assert.equal(app.saveCount(), 1);
});

test("cancelling folder selection preserves the session until save or explicit discard", async () => {
  const app = harness();
  app.run("saveFolder = null");
  await app.run("startRecording()");
  app.run("stopRecording()");
  await app.settled("pending");
  assert.equal(app.discarded(), false);
  app.run('saveFolder = "new-folder"');
  await app.run("retrySaveRecording()");
  assert.equal(app.saveCount(), 1);
  assert.equal(app.bytes().toString(), "last");
});

test("temporary chunk write failure stops the microphone and retries the same bytes", async () => {
  const app = harness({ appendFailures: 1 });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: new Blob(["first"]) });
  await app.settled("pending");
  assert.ok(app.tracks.every((track) => track.stopped));
  await app.run("retrySaveRecording()");
  assert.equal(app.bytes().toString(), "firstlast");
  assert.equal(app.saveCount(), 1);
});

test("large chunks are transferred in bounded binary slices and playback uses a URL", async () => {
  const payload = Buffer.alloc(600 * 1024, 37);
  const app = harness({ finalBytes: "" });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: new Blob([payload]) });
  app.run("stopRecording()");
  await app.settled("idle");
  assert.deepEqual(app.bytes(), payload);
  assert.equal(app.calls.filter((call) => call.command === "append_recording").length, 3);
  await app.run('selectRecording("test.webm")');
  assert.equal(app.node("#audio-player").src, "http://recording.localhost/7");
  assert.equal(app.calls.some((call) => call.command === "load_recording"), false);
});

test("a slow disk stops capture at the queue limit and still saves queued data", async () => {
  const gate = deferred();
  const app = harness({ appendGate: gate, finalBytes: "" });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: new Blob([Buffer.alloc(8 * 1024 * 1024, 3)]) });
  assert.notEqual(app.run("recordingState"), "recording");
  assert.ok(app.tracks.every((track) => track.stopped));
  gate.resolve();
  await app.settled("idle");
  assert.equal(app.bytes().length, 8 * 1024 * 1024);
  assert.match(app.node("#message").textContent, /上限/);
});

test("encoder setup failure releases the microphone and removes only the empty session", async () => {
  const app = harness();
  app.run('defaultFormat = "mp3"');
  await app.run("startRecording()");
  assert.equal(app.run("recordingState"), "idle");
  assert.ok(app.tracks.every((track) => track.stopped));
  assert.equal(app.discarded(), true);
});

test("MP3 final bytes survive save failure and can be saved again", async () => {
  const app = harness({ mp3: true, saveFailures: 1 });
  app.run('defaultFormat = "mp3"');
  await app.run("startRecording()");
  app.run("stopRecording()");
  await app.settled("pending");
  assert.ok(app.tracks.every((track) => track.stopped));
  await app.run("retrySaveRecording()");
  assert.deepEqual(app.bytes(), Buffer.from([1, 2, 3]));
  assert.equal(app.saveCount(), 1);
});
