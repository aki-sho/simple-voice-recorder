export function createPlaybackQueue(invoke) {
  let generation = 0;
  let queue = Promise.resolve();

  return function change(fileName, onOpen, onError) {
    const request = ++generation;
    queue = queue.then(async () => {
      if (request !== generation) return;
      try {
        await invoke("close_recording");
        if (!fileName || request !== generation) return;
        const id = await invoke("open_recording", { fileName });
        if (request === generation) onOpen(id);
      } catch (error) {
        if (request === generation) onError(error);
      }
    });
    return queue;
  };
}

export function uniqueFiles(files) {
  return [...new Map(files.map((file) => [file.name, file])).values()];
}
