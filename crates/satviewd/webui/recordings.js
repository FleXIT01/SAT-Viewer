// Recording the current channel, the list of recordings and their playback.

const MAX_RECORDING_SECONDS = 4 * 3600;
const AHEAD_SECONDS = 30;
const BEHIND_SECONDS = 60;

const recordButton = el("record");
const recordLength = el("record-length");
const recordingFormat = el("recording-format");
// Recording goes on a little, because programmes often end late.
const AFTER_EVENT_SECONDS = 300;

function showRecording(active, recording, problem) {
  if (active && recording) {
    const minutes = Math.floor((Date.now() / 1000 - recording.since_unix) / 60);
    recordButton.textContent = `● Aufnahme stoppen (${Math.max(0, minutes)} min)`;
    recordButton.title = `Aufgenommen wird: ${recording.channel}, bis ${formatTime(recording.until_unix)}`;
  } else {
    recordButton.textContent = active ? "● Aufnahme stoppen" : "Aufnehmen";
    recordButton.title = "";
  }
  recordButton.classList.toggle("recording", active);
  if (active && !state.recording) message(`Aufnahme läuft: ${recording?.channel || ""}`, "warn");
  if (!active && state.recording) {
    if (problem) message(`Aufnahme abgebrochen: ${problem}`, "error");
    else message("Aufnahme gespeichert. Du findest sie unter „Aufnahmen“.", "ok");
  }
  recordLength.disabled = active;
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

// Seconds to record, or null if the end of the programme is not known.
function wantedLength(service) {
  if (recordLength.value === "open") return MAX_RECORDING_SECONDS;
  if (recordLength.value !== "event") return Number(recordLength.value);
  const event = currentEvent(state.now.get(service.id));
  if (!event) return null;
  return event.start_unix + event.duration_seconds + AFTER_EVENT_SECONDS - unixNow();
}

async function recordCurrent() {
  const service = state.current;
  if (!service) {
    message("Wähle zuerst einen Sender.", "warn");
    return;
  }
  const seconds = wantedLength(service);
  if (seconds === null) {
    message("Das Ende der Sendung ist nicht bekannt. Wähle neben „Aufnehmen“ eine andere Dauer.", "warn");
    return;
  }
  const watching = state.player && !state.player.recording;
  // The recording takes over the tuner and then also provides the picture.
  stopPlayback();
  message("Aufnahme startet …");
  const response = await fetchWhenTunerIsFree(
    `/api/record?id=${service.id}&seconds=${Math.round(seconds)}`,
    { method: "POST" },
  );
  const payload = await response.json();
  if (!payload.ok) throw new Error(payload.error || "nicht gestartet");
  await loadStatus();
  if (watching && state.current === service && !state.player) void startPlayback(service);
}

function recordingTitle(name) {
  return name.replace(/(-\d{9,})?\.(ts|mp4)$/, "").replaceAll("-", " ");
}

function recordingStart(file) {
  return Number(file.name.match(/-(\d{9,})\.(ts|mp4)$/)?.[1]) || file.modified_unix;
}

function playingTime(seconds) {
  if (seconds === null || seconds === undefined) return "";
  return seconds < 60 ? `${Math.round(seconds)} s` : formatDuration(seconds);
}

function fileSize(bytes) {
  const megabytes = bytes / (1024 * 1024);
  return megabytes < 1000 ? `${megabytes.toFixed(0)} MB` : `${(megabytes / 1024).toFixed(1)} GB`;
}

let progressTimer = 0;

async function loadRecordings() {
  try {
    const payload = await getJson("/api/recordings");
    const files = payload.recordings || [];
    ui.recordingList.innerHTML = "";
    if (files.length === 0) {
      ui.recordingList.innerHTML = '<div class="empty">Noch keine Aufnahmen.</div>';
      return;
    }
    const names = new Set(files.map((file) => file.name));
    for (const file of files) ui.recordingList.appendChild(recordingRow(file, names));
    clearTimeout(progressTimer);
    if (files.some((file) => file.converting !== null)) {
      progressTimer = setTimeout(() => {
        if (state.panel === "recordings") void loadRecordings();
      }, 3000);
    }
  } catch (error) {
    ui.recordingList.textContent = `Aufnahmen nicht ladbar: ${error}`;
  }
}

function recordingRow(file, names) {
  const row = document.createElement("div");
  row.className = "row epg-row recording-row";
  const name = document.createElement("span");
  name.className = "epg-name";
  name.textContent = recordingTitle(file.name);
  name.title = file.name;
  const time = document.createElement("span");
  time.className = "epg-time";
  time.textContent = formatTime(recordingStart(file));
  const size = document.createElement("span");
  size.className = "epg-duration";
  const converting = file.converting !== null;
  const isMp4 = file.name.endsWith(".mp4");
  size.textContent = [
    file.running ? "läuft noch" : playingTime(file.duration_seconds),
    fileSize(file.size),
    converting ? `wird MP4 (${file.converting} %)` : isMp4 ? "MP4" : "TS",
  ]
    .filter(Boolean)
    .join(" · ");
  const play = document.createElement("button");
  play.className = "button small";
  play.textContent = "Ansehen";
  play.addEventListener("click", () => playRecording(file));
  const download = document.createElement("a");
  download.className = "button ghost small";
  download.href = `/api/recordings/download?file=${encodeURIComponent(file.name)}`;
  download.download = file.name;
  download.textContent = "Herunterladen";
  const actions = document.createElement("span");
  actions.className = "badges";
  actions.append(play, download);
  const addAction = (text, action) => {
    const button = document.createElement("button");
    button.className = "button ghost small";
    button.textContent = text;
    button.addEventListener("click", () => action(file.name));
    actions.append(button);
  };
  if (!file.running && !converting) {
    if (!isMp4 && !names.has(file.name.replace(/\.ts$/, ".mp4"))) addAction("In MP4", convertRecording);
    addAction("Umbenennen", renameRecording);
    addAction("Löschen", deleteRecording);
  }
  row.append(time, name, size, actions);
  return row;
}

async function changeRecording(action, name, parameters = "") {
  try {
    await getJson(`/api/recordings/${action}?file=${encodeURIComponent(name)}${parameters}`, {
      method: "POST",
    });
    return true;
  } catch (error) {
    message(error.message || String(error), "error");
    return false;
  } finally {
    await loadRecordings();
  }
}

async function convertRecording(name) {
  if (await changeRecording("convert", name)) {
    message("Die Aufnahme wird umgewandelt. Das Original bleibt erhalten.", "ok");
  }
}

async function renameRecording(name) {
  const title = window.prompt("Neuer Name der Aufnahme:", recordingTitle(name));
  if (!title?.trim()) return;
  if (state.player?.recording === name) stopPlayback();
  await changeRecording("rename", name, `&title=${encodeURIComponent(title)}`);
}

async function loadRecordingFormat() {
  const { config } = await getJson("/api/config");
  recordingFormat.value = config.recording.format;
}

async function saveRecordingFormat() {
  try {
    const { config } = await getJson("/api/config");
    config.recording.format = recordingFormat.value;
    await getJson("/api/config", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(config),
    });
    if (state.configPayload) state.configPayload.config.recording = config.recording;
    message(`Neue Aufnahmen werden als ${recordingFormat.value.toUpperCase()} gespeichert.`, "ok");
  } catch (error) {
    message(`Format nicht gespeichert: ${error.message || error}`, "error");
    void loadRecordingFormat().catch(() => {});
  }
}

async function deleteRecording(name) {
  if (!window.confirm(`„${recordingTitle(name)}“ endgültig löschen?`)) return;
  if (state.player?.recording === name) stopPlayback();
  await changeRecording("delete", name);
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

// The browser plays MP4 files and jumps in them by itself.
function playMp4(file, player) {
  const { signal } = player.controller;
  ui.video.addEventListener(
    "loadedmetadata",
    () => {
      startPicture(ui.video, el("picture"), file.interlaced);
      showPlaying(player);
    },
    { once: true, signal },
  );
  ui.video.addEventListener(
    "error",
    () => {
      stopPlayback();
      message("Der Browser kann diese Aufnahme nicht abspielen. Lade sie für VLC herunter.", "error");
    },
    { once: true, signal },
  );
  ui.video.src = `/api/recordings/download?file=${encodeURIComponent(file.name)}`;
}

function showPlaying(player) {
  ui.overlay.classList.add("hidden");
  ui.fullscreen.disabled = false;
  ui.nowPlaying.textContent = `Aufnahme: ${recordingTitle(player.recording)}`;
  message("Aufnahme wird abgespielt. Mit der Leiste im Bild kannst du spulen.", "ok");
  void ui.video.play().catch(() => {});
}

async function playRecording(file) {
  const { name } = file;
  stopPlayback();
  state.current = null;
  renderServices();
  const title = recordingTitle(name);
  const player = { controller: new AbortController(), url: null, recording: name, tracks: {} };
  state.player = player;
  ui.stop.disabled = false;
  message(`Lade ${title} …`);

  if (name.endsWith(".mp4")) {
    playMp4(file, player);
    return;
  }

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
    showPlaying(player);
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
recordLength.value = localStorage.getItem("record-length") || "open";
recordLength.addEventListener("change", () => localStorage.setItem("record-length", recordLength.value));
recordingFormat.addEventListener("change", saveRecordingFormat);
void loadRecordingFormat().catch(() => {});
