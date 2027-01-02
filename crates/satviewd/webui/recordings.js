// Recording the current channel, the list of recordings and their playback.

const MAX_RECORDING_SECONDS = 4 * 3600;
const AHEAD_SECONDS = 30;
const BEHIND_SECONDS = 60;

const recordButton = el("record");

function showRecording(active, recording) {
  if (active && recording) {
    const minutes = Math.floor((Date.now() / 1000 - recording.since_unix) / 60);
    recordButton.textContent = `● Aufnahme stoppen (${Math.max(0, minutes)} min)`;
    recordButton.title = `Aufgenommen wird: ${recording.channel}`;
  } else {
    recordButton.textContent = active ? "● Aufnahme stoppen" : "Aufnehmen";
    recordButton.title = "";
  }
  recordButton.classList.toggle("recording", active);
  if (active && !state.recording) message(`Aufnahme läuft: ${recording?.channel || ""}`, "warn");
  if (!active && state.recording) message("Aufnahme gespeichert. Du findest sie unter „Aufnahmen“.", "ok");
  const changed = active !== state.recording;
  state.recording = active;
  if (changed && state.panel === "recordings") void loadRecordings();
}

// Another channel than the one being recorded cannot be received.
function blockedByRecording(service) {
  const running = state.recording && state.status?.recording_now;
  if (!running || running.service_id === service.id) return false;
  message(
    `Es läuft eine Aufnahme von ${running.channel}. So lange kannst du nur diesen Sender oder fertige Aufnahmen ansehen.`,
    "warn",
  );
  return true;
}

async function toggleRecording() {
  recordButton.disabled = true;
  try {
    if (state.recording) await stopRecording();
    else await recordCurrent();
  } catch (error) {
    message(`Aufnahme: ${error.message || error}`, "error");
  } finally {
    recordButton.disabled = false;
    void loadStatus();
  }
}

async function stopRecording() {
  const recorded = state.status?.recording_now?.service_id;
  message("Aufnahme wird beendet …");
  await getJson("/api/record/stop", { method: "POST" });
  showRecording(false);
  // The picture came from the recording and now comes from the tuner again.
  if (state.player && !state.player.recording && state.current?.id === recorded) {
    void startPlayback(state.current);
  }
}

async function recordCurrent() {
  const service = state.current;
  if (!service) {
    message("Wähle zuerst einen Sender.", "warn");
    return;
  }
  const watching = state.player && !state.player.recording;
  // The recording takes over the tuner and then also provides the picture.
  stopPlayback();
  message("Aufnahme startet …");
  const response = await fetchWhenTunerIsFree(
    `/api/record?id=${service.id}&seconds=${MAX_RECORDING_SECONDS}`,
    { method: "POST" },
  );
  const payload = await response.json();
  if (!payload.ok) throw new Error(payload.error || "nicht gestartet");
  await loadStatus();
  if (watching && state.current === service && !state.player) void startPlayback(service);
}

function recordingTitle(name) {
  return name.replace(/(-\d{9,})?\.ts$/, "").replaceAll("-", " ");
}

function recordingStart(file) {
  return Number(file.name.match(/-(\d{9,})\.ts$/)?.[1]) || file.modified_unix;
}

function playingTime(seconds) {
  if (seconds === null || seconds === undefined) return "";
  return seconds < 60 ? `${Math.round(seconds)} s` : formatDuration(seconds);
}

function fileSize(bytes) {
  const megabytes = bytes / (1024 * 1024);
  return megabytes < 1000 ? `${megabytes.toFixed(0)} MB` : `${(megabytes / 1024).toFixed(1)} GB`;
}

async function loadRecordings() {
  try {
    const payload = await getJson("/api/recordings");
    const files = payload.recordings || [];
    ui.recordingList.innerHTML = "";
    if (files.length === 0) {
      ui.recordingList.innerHTML = '<div class="empty">Noch keine Aufnahmen.</div>';
      return;
    }
    for (const file of files) ui.recordingList.appendChild(recordingRow(file));
  } catch (error) {
    ui.recordingList.textContent = `Aufnahmen nicht ladbar: ${error}`;
  }
}

function recordingRow(file) {
  const row = document.createElement("div");
  row.className = "row epg-row";
  const name = document.createElement("span");
  name.className = "epg-name";
  name.textContent = recordingTitle(file.name);
  name.title = file.name;
  const time = document.createElement("span");
  time.className = "epg-time";
  time.textContent = formatTime(recordingStart(file));
  const size = document.createElement("span");
  size.className = "epg-duration";
  size.textContent = [
    file.running ? "läuft noch" : playingTime(file.duration_seconds),
    fileSize(file.size),
  ]
    .filter(Boolean)
    .join(" · ");
  const play = document.createElement("button");
  play.className = "button small";
  play.textContent = "Ansehen";
  play.addEventListener("click", () => playRecording(file.name));
  const download = document.createElement("a");
  download.className = "button ghost small";
  download.href = `/api/recordings/download?file=${encodeURIComponent(file.name)}`;
  download.download = file.name;
  download.textContent = "Herunterladen";
  const actions = document.createElement("span");
  actions.className = "badges";
  actions.append(play, download);
  if (!file.running) {
    const remove = document.createElement("button");
    remove.className = "button ghost small";
    remove.textContent = "Löschen";
    remove.addEventListener("click", () => deleteRecording(file.name));
    actions.append(remove);
  }
  row.append(time, name, size, actions);
  return row;
}

async function deleteRecording(name) {
  if (!window.confirm(`„${recordingTitle(name)}“ endgültig löschen?`)) return;
  if (state.player?.recording === name) stopPlayback();
  try {
    await getJson(`/api/recordings/delete?file=${encodeURIComponent(name)}`, { method: "POST" });
  } catch (error) {
    message(error.message || String(error), "error");
  }
  await loadRecordings();
}

const pause = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

function isBuffered(time) {
  const { buffered } = ui.video;
  for (let index = 0; index < buffered.length; index += 1) {
    if (time >= buffered.start(index) - 0.05 && time < buffered.end(index)) return true;
  }
  return false;
}

function whenUpdated(sourceBuffer) {
  if (!sourceBuffer.updating) return Promise.resolve();
  return new Promise((resolve) => {
    sourceBuffer.addEventListener("updateend", resolve, { once: true });
  });
}

async function removeRange(sourceBuffer, start, end) {
  await whenUpdated(sourceBuffer);
  sourceBuffer.remove(start, end);
  await whenUpdated(sourceBuffer);
}

async function appendData(sourceBuffer, data) {
  await whenUpdated(sourceBuffer);
  try {
    sourceBuffer.appendBuffer(data);
  } catch (error) {
    // The browser allows less than a minute for this picture quality.
    const end = ui.video.currentTime - 5;
    if (error.name !== "QuotaExceededError" || end <= 0) throw error;
    await removeRange(sourceBuffer, 0, end);
    sourceBuffer.appendBuffer(data);
  }
  await whenUpdated(sourceBuffer);
}

async function playRecording(name) {
  stopPlayback();
  state.current = null;
  renderServices();
  const title = recordingTitle(name);
  const player = { controller: new AbortController(), url: null, recording: name, tracks: {} };
  state.player = player;
  ui.stop.disabled = false;
  message(`Lade ${title} …`);

  const mediaSource = new MediaSource();
  player.url = URL.createObjectURL(mediaSource);
  ui.video.src = player.url;
  await new Promise((resolve) => {
    mediaSource.addEventListener("sourceopen", resolve, { once: true });
    player.controller.signal.addEventListener("abort", resolve, { once: true });
  });

  let loading = null;
  let finished = Promise.resolve();
  const load = (time) => {
    loading?.abort();
    loading = new AbortController();
    const { signal } = loading;
    const previous = finished;
    finished = (async () => {
      await previous;
      try {
        if (!signal.aborted) await loadRecordingFrom(time, player, mediaSource, signal);
      } catch (error) {
        if (signal.aborted || state.player !== player) return;
        stopPlayback();
        message(player.failure || `Aufnahme nicht abspielbar: ${error.message || error}`, "error");
      }
    })();
  };

  let seekTimer = 0;
  const seek = () => {
    clearTimeout(seekTimer);
    if (isBuffered(ui.video.currentTime)) return;
    // Dragging the position sends many of these events.
    seekTimer = setTimeout(() => load(ui.video.currentTime), 200);
  };
  ui.video.addEventListener("seeking", seek, { signal: player.controller.signal });
  player.controller.signal.addEventListener("abort", () => {
    clearTimeout(seekTimer);
    loading?.abort();
  });
  if (!player.controller.signal.aborted) load(0);
}

async function loadRecordingFrom(time, player, mediaSource, signal) {
  const query = `file=${encodeURIComponent(player.recording)}&start=${time.toFixed(2)}`;
  const response = await fetch(`/mse/recording?${query}`, { signal });
  if (!response.ok) throw new Error(await response.text());
  const start = Number(response.headers.get("X-Start"));
  const duration = Number(response.headers.get("X-Duration"));
  const parts = mediaParts(response);
  const header = (await parts.next()).value;
  const media = [header.video, header.audio];
  const isFirst = !Object.keys(player.tracks).length;
  // All tracks must exist before the first data arrives.
  for (const [tag, track] of media.entries()) {
    if (!track || !isFirst) continue;
    if (MediaSource.isTypeSupported(track.mime)) {
      player.tracks[tag] = mediaSource.addSourceBuffer(track.mime);
    } else if (tag === 0 || !header.video) {
      throw new Error("Der Browser unterstützt dieses Format nicht. Lade die Datei für VLC herunter.");
    }
  }
  for (const [tag, track] of media.entries()) {
    const sourceBuffer = player.tracks[tag];
    if (!track || !sourceBuffer) continue;
    if (!isFirst) await removeRange(sourceBuffer, 0, Infinity);
    sourceBuffer.timestampOffset = start;
    await appendData(sourceBuffer, base64ToBytes(track.init));
    signal.throwIfAborted();
  }
  if (isFirst) {
    if (duration > 0) mediaSource.duration = duration;
    player.startedAt = Date.now();
    player.interlaced = Boolean(header.video?.interlaced);
    if (header.video) startPicture(ui.video, el("picture"), player.interlaced);
    ui.overlay.classList.add("hidden");
    ui.fullscreen.disabled = false;
    ui.nowPlaying.textContent = `Aufnahme: ${recordingTitle(player.recording)}`;
    message("Aufnahme wird abgespielt. Mit der Leiste im Bild kannst du spulen.", "ok");
    void ui.video.play().catch(() => {});
  }

  for await (const { tag, payload } of parts) {
    const sourceBuffer = player.tracks[tag];
    if (!sourceBuffer) continue;
    await appendData(sourceBuffer, payload);
    signal.throwIfAborted();
    const { buffered } = ui.video;
    if (!buffered.length) continue;
    // The first picture can begin a moment after the requested time.
    if (ui.video.currentTime < buffered.start(0)) ui.video.currentTime = buffered.start(0) + 0.01;
    while (buffered.length && bufferedRange().end - ui.video.currentTime > AHEAD_SECONDS) {
      await pause(250);
      signal.throwIfAborted();
    }
    const old = ui.video.currentTime - BEHIND_SECONDS;
    const own = sourceBuffer.buffered;
    if (own.length && own.start(0) < old - 10) await removeRange(sourceBuffer, 0, old);
  }
  signal.throwIfAborted();
  if (mediaSource.readyState === "open") mediaSource.endOfStream();
}

recordButton.addEventListener("click", toggleRecording);
