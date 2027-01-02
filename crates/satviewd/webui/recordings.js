// Recording the current channel, the list of recordings and their playback.

const MAX_RECORDING_SECONDS = 4 * 3600;
const AHEAD_SECONDS = 30;
const BEHIND_SECONDS = 60;

const recordButton = el("record");
const recordLength = el("record-length");
const recordingFormat = el("recording-format");
const recordingWake = el("recording-wake");
const timeshiftHours = el("timeshift-hours");
// Recording goes on a little, because programmes often end late.
const AFTER_EVENT_SECONDS = 300;

function recordingOf(service) {
  return service && state.recordings.find((recording) => recording.service_id === service.id);
}

function showRecordings(recordings, problem) {
  const files = (list) => list.map((recording) => recording.file).join();
  const changed = files(recordings) !== files(state.recordings);
  const started = recordings.filter(
    ({ file }) => !state.recordings.some((known) => known.file === file),
  );
  const ended = state.recordings.filter(({ file }) => !recordings.some((known) => known.file === file));
  state.recordings = recordings;
  if (ended.length) {
    if (problem) message(`Aufnahme abgebrochen: ${problem}`, "error");
    else message("Aufnahme gespeichert. Du findest sie unter „Aufnahmen“.", "ok");
  } else if (started.length) {
    message(`Aufnahme läuft: ${started.map((recording) => recording.channel).join(", ")}`, "warn");
  }
  showRecordButton();
  const list = el("running-recordings");
  list.hidden = !recordings.length;
  list.replaceChildren(
    ...recordings.map((recording) => {
      const entry = document.createElement("span");
      entry.className = "running-recording";
      const minutes = Math.max(0, Math.floor((unixNow() - recording.since_unix) / 60));
      entry.textContent = `● ${recording.channel} · ${minutes} min`;
      entry.title = `bis ${formatTime(recording.until_unix)}`;
      const stop = document.createElement("button");
      stop.className = "button ghost small";
      stop.textContent = "Stopp";
      stop.setAttribute("aria-label", `Aufnahme von ${recording.channel} stoppen`);
      stop.addEventListener("click", () => toggleRecording(recording));
      entry.append(stop);
      return entry;
    }),
  );
  if (!changed) return;
  renderServices();
  if (state.panel === "recordings") void loadRecordings();
}

// The button belongs to the channel on screen.
function showRecordButton() {
  const running = recordingOf(state.current);
  recordButton.textContent = running ? "● Aufnahme stoppen" : "Aufnehmen";
  recordButton.classList.toggle("recording", Boolean(running));
  recordLength.disabled = Boolean(running);
}

// While something is recorded, only channels of that frequency can be received.
function blockedByRecording(service) {
  const other = state.recordings
    .map((recording) => state.services.find((known) => known.id === recording.service_id))
    .find((recorded) => recorded && !sameFrequency(recorded, service));
  if (!other) return false;
  message(
    `Es läuft eine Aufnahme von ${other.name}. So lange gehen nur Sender derselben Frequenz (in der Liste hell) und fertige Aufnahmen.`,
    "warn",
  );
  return true;
}

/** Starts or ends recording a channel, or ends the given recording. */
async function toggleRecording(recording, service = state.current) {
  recordButton.disabled = true;
  try {
    if (recording) await stopRecording(recording);
    else await recordService(service);
  } catch (error) {
    message(`Aufnahme: ${error.message || error}`, "error");
  } finally {
    recordButton.disabled = false;
    void loadStatus();
  }
}

async function stopRecording(recording) {
  message("Aufnahme wird beendet …");
  await getJson(`/api/record/stop?file=${encodeURIComponent(recording.file)}`, { method: "POST" });
}

// Seconds to record, or null if the end of the programme is not known.
function wantedLength(service) {
  if (recordLength.value === "open") return MAX_RECORDING_SECONDS;
  if (recordLength.value !== "event") return Number(recordLength.value);
  const event = currentEvent(state.now.get(service.id));
  if (!event) return null;
  return event.start_unix + event.duration_seconds + AFTER_EVENT_SECONDS - unixNow();
}

async function recordService(service) {
  if (!service) {
    message("Wähle zuerst einen Sender.", "warn");
    return;
  }
  if (blockedByRecording(service)) return;
  const seconds = wantedLength(service);
  if (seconds === null) {
    message("Das Ende der Sendung ist nicht bekannt. Wähle neben „Aufnehmen“ eine andere Dauer.", "warn");
    return;
  }
  const watched = channelsInUse().find((used) => !sameFrequency(used, service));
  if (watched) {
    const question = `${service.name} liegt auf einer anderen Frequenz als ${watched.name}. Für die Aufnahme wird umgeschaltet. Aufnehmen?`;
    if (!window.confirm(question)) return;
    closeTiles();
    stopPlayback();
  }
  message(`Aufnahme von ${service.name} startet …`);
  const response = await fetchWhenTunerIsFree(
    `/api/record?id=${service.id}&seconds=${Math.round(seconds)}`,
    { method: "POST" },
  );
  const payload = await response.json();
  if (!payload.ok) throw new Error(payload.error || "nicht gestartet");
  await loadStatus();
  if (watched) void startPlayback(service);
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

// An hour in HD needs about 4 GB.
function showFreeSpace(bytes) {
  if (bytes === null || bytes === undefined) return;
  const space = el("recording-space");
  const hours = Math.floor(bytes / 4e9);
  space.textContent = `Frei: ${fileSize(bytes)}, das reicht für etwa ${hours} Stunden in HD.`;
  space.classList.toggle("warn", hours < 5);
}

let shownRecordings = "";

async function loadRecordings() {
  try {
    const payload = await getJson("/api/recordings");
    const files = payload.recordings || [];
    showFreeSpace(payload.free_bytes);
    // Drawing the list again would load all preview pictures again.
    const shown = JSON.stringify(files);
    if (shown === shownRecordings && ui.recordingList.children.length) return;
    shownRecordings = shown;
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

function clockTime(seconds) {
  const parts = [Math.floor(seconds / 60) % 60, Math.floor(seconds) % 60];
  if (seconds >= 3600) parts.unshift(Math.floor(seconds / 3600));
  return parts.map((part, index) => (index ? String(part).padStart(2, "0") : part)).join(":");
}

function recordingProblem(file) {
  const { disturbed_seconds: disturbed, scrambled_seconds: scrambled } = file.info;
  // The module needs a moment at the start.
  if (scrambled > 10) return `⚠ ${playingTime(scrambled)} verschlüsselt. Prüfe CI-Modul und Karte.`;
  if (disturbed > 2) return `⚠ Empfang an ${disturbed} Sekunden gestört`;
  return "";
}

const previewObserver = new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) {
    if (!isIntersecting) continue;
    previewObserver.unobserve(target);
    target.src = target.dataset.src;
  }
});

// A short silent piece of the recording serves as its picture.
function recordingPreview(file) {
  const video = document.createElement("video");
  video.className = "recording-preview";
  video.muted = true;
  video.preload = "auto";
  video.tabIndex = -1;
  if (file.running) return video;
  const name = encodeURIComponent(file.name);
  if (file.name.endsWith(".mp4")) {
    video.preload = "metadata";
    const second = Math.min(900, (file.duration_seconds || 0) * 0.3);
    video.dataset.src = `/api/recordings/download?file=${name}#t=${second.toFixed(1)}`;
  } else {
    video.dataset.src = `/api/recordings/preview?file=${name}`;
  }
  previewObserver.observe(video);
  return video;
}

function recordingRow(file, names) {
  const row = document.createElement("div");
  row.className = "row epg-row recording-row";
  const name = document.createElement("span");
  name.className = "epg-name";
  name.textContent = file.info.title || recordingTitle(file.name);
  name.title = file.name;
  const text = [file.info.channel, file.info.text].filter(Boolean).join(" · ");
  if (text) {
    const details = document.createElement("span");
    details.className = "recording-text";
    details.textContent = text;
    details.title = text;
    name.append(details);
  }
  const problem = recordingProblem(file);
  if (problem) {
    const warning = document.createElement("span");
    warning.className = "recording-text recording-problem";
    warning.textContent = problem;
    name.append(warning);
  }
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
    converting ? `wird umgewandelt (${file.converting} %)` : isMp4 ? "MP4" : "TS",
  ]
    .filter(Boolean)
    .join(" · ");
  const play = document.createElement("button");
  play.className = "button small";
  const seen = file.info.position;
  play.textContent = seen > 0 ? `Weiter ab ${clockTime(seen)}` : "Ansehen";
  play.addEventListener("click", () => playRecording(file));
  const download = document.createElement("a");
  download.className = "button ghost small";
  download.href = `/api/recordings/download?file=${encodeURIComponent(file.name)}`;
  download.download = file.name;
  download.textContent = "Herunterladen";
  const actions = document.createElement("span");
  actions.className = "badges";
  const beside = document.createElement("button");
  beside.className = "button ghost small";
  beside.textContent = "▦ Dazu";
  beside.title = "Neben dem laufenden Bild zeigen";
  beside.addEventListener("click", () => addPicture(file));
  actions.append(play, beside, download);
  const addAction = (text, action) => {
    const button = document.createElement("button");
    button.className = "button ghost small";
    button.textContent = text;
    button.addEventListener("click", () => action(file.name));
    actions.append(button);
  };
  if (!file.running && !converting) {
    if (!isMp4 && !names.has(file.name.replace(/\.ts$/, ".mp4"))) addAction("In MP4", convertRecording);
    addAction("Schneiden", () => openCutter(file));
    addAction("Umbenennen", renameRecording);
    addAction("Löschen", deleteRecording);
  }
  row.append(recordingPreview(file), time, name, size, actions);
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

async function loadRecordingSettings() {
  const { config } = await getJson("/api/config");
  recordingFormat.value = config.recording.format;
  recordingWake.checked = config.recording.wake;
  timeshiftHours.value = config.recording.timeshift_hours;
}

async function saveRecordingSettings() {
  try {
    const { config } = await getJson("/api/config");
    const formatChanged = config.recording.format !== recordingFormat.value;
    config.recording.format = recordingFormat.value;
    const wakeChanged = config.recording.wake !== recordingWake.checked;
    config.recording.wake = recordingWake.checked;
    config.recording.timeshift_hours = Number(timeshiftHours.value);
    await getJson("/api/config", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(config),
    });
    if (state.configPayload) state.configPayload.config.recording = config.recording;
    if (formatChanged) {
      message(`Neue Aufnahmen werden als ${recordingFormat.value.toUpperCase()} gespeichert.`, "ok");
    } else if (!wakeChanged) {
      message("Gespeichert. Das Zurückspulen gilt ab dem nächsten Umschalten.", "ok");
      void loadStatus();
    } else if (recordingWake.checked) {
      message("Der PC wacht für geplante Aufnahmen auf, wenn er im Standby ist. Ganz ausgeschaltet geht das nicht.", "ok");
    } else {
      message("Der PC wird nicht mehr aufgeweckt.", "ok");
    }
  } catch (error) {
    message(`Nicht gespeichert: ${error.message || error}`, "error");
    void loadRecordingSettings().catch(() => {});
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
      if (player.from) ui.video.currentTime = player.from;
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

// Saves the place, so that watching can go on there later.
function rememberPosition(player) {
  const { signal } = player.controller;
  let saved = player.from || 0;
  const save = (second) => {
    saved = second;
    const query = `file=${encodeURIComponent(player.recording)}&second=${second.toFixed(1)}`;
    void fetch(`/api/recordings/position?${query}`, { method: "POST", keepalive: true }).catch(() => {});
  };
  const current = () => {
    const { currentTime, duration } = ui.video;
    // The beginning and the credits are not worth going on from.
    return currentTime < 30 || currentTime > duration * 0.97 ? 0 : currentTime;
  };
  ui.video.addEventListener(
    "timeupdate",
    () => {
      if (Math.abs(ui.video.currentTime - saved) > 15) save(current());
    },
    { signal },
  );
  ui.video.addEventListener("pause", () => save(current()), { signal });
  ui.video.addEventListener("ended", () => save(0), { signal });
}

function showPlaying(player) {
  ui.overlay.classList.add("hidden");
  ui.fullscreen.disabled = false;
  ui.nowPlaying.textContent = `Aufnahme: ${recordingTitle(player.recording)}`;
  message("Aufnahme wird abgespielt. Mit der Leiste im Bild kannst du spulen.", "ok");
  arrangePictures();
  rememberPosition(player);
  void ui.video.play().catch(() => {});
}

async function playRecording(file) {
  const { name } = file;
  stopPlayback();
  state.current = null;
  renderServices();
  const title = recordingTitle(name);
  const from = file.info?.position || 0;
  const player = { controller: new AbortController(), url: null, recording: name, tracks: {}, from };
  state.player = player;
  showRecordButton();
  arrangePictures();
  rememberChannel(file.info?.channel || "");
  ui.stop.disabled = false;
  message(`Lade ${title} …`);

  if (name.endsWith(".mp4")) {
    playMp4(file, player);
    return;
  }

  player.address = (time) => `/mse/recording?file=${encodeURIComponent(name)}&start=${time.toFixed(2)}`;
  try {
    await playFromDisk(player, from);
  } catch (error) {
    if (state.player !== player) return;
    stopPlayback();
    message(player.failure || `Aufnahme nicht abspielbar: ${error.message || error}`, "error");
  }
}

/** Shows a running channel that the server keeps on disk. Ends with the stream. */
async function playTimeshift(service, player) {
  player.address = (time) =>
    `/mse/timeshift?id=${service.id}${time === null ? "" : `&start=${time.toFixed(2)}`}`;
  player.onPlaying = (header) => {
    ui.overlay.classList.add("hidden");
    ui.fullscreen.disabled = false;
    ui.live.disabled = false;
    ui.nowPlaying.textContent = header.video
      ? `${service.name} · ${header.video.width}×${header.video.height}`
      : `${service.name} · Radio`;
    message(`Wiedergabe läuft: ${service.name}. Mit der Leiste im Bild kannst du zurückspulen.`, "ok");
    arrangePictures();
    player.loadEpg();
    void ui.video.play().catch(() => {});
  };
  await playFromDisk(player, null);
}

// Loads the media from any place. Resolves at the end, which for recordings
// does not stop the picture.
async function playFromDisk(player, from) {
  const mediaSource = new MediaSource();
  player.url = URL.createObjectURL(mediaSource);
  ui.video.src = player.url;
  await new Promise((resolve) => {
    mediaSource.addEventListener("sourceopen", resolve, { once: true });
    player.controller.signal.addEventListener("abort", resolve, { once: true });
  });
  if (player.controller.signal.aborted) return;

  await new Promise((resolve, reject) => {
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
          if (signal.aborted) return;
          await loadRecordingFrom(time, player, mediaSource, signal);
          if (player.onPlaying) resolve();
        } catch (error) {
          if (!signal.aborted) reject(error);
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
    player.reload = () => load(ui.video.currentTime);
    player.goLive = () => {
      player.jump = true;
      load(null);
    };
    ui.video.addEventListener("seeking", seek, { signal: player.controller.signal });
    player.controller.signal.addEventListener("abort", () => {
      clearTimeout(seekTimer);
      loading?.abort();
      resolve();
    });
    load(from);
  });
}

async function loadRecordingFrom(time, player, mediaSource, signal) {
  const response = await fetchWhenTunerIsFree(`${player.address(time)}${audioQuery("&")}`, { signal });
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
    (player.onPlaying || (() => showPlaying(player)))(header);
  } else if (duration > mediaSource.duration) {
    mediaSource.duration = duration;
  }

  for await (const { tag, payload } of parts) {
    if (takeExtras(tag, payload, start)) continue;
    const sourceBuffer = player.tracks[tag];
    if (!sourceBuffer) continue;
    await appendData(sourceBuffer, payload);
    signal.throwIfAborted();
    const { buffered } = ui.video;
    if (!buffered.length) continue;
    // The first picture can begin a moment after the requested time.
    if (ui.video.currentTime < buffered.start(0) || player.jump) {
      player.jump = false;
      ui.video.currentTime = buffered.start(0) + 0.01;
    }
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

recordButton.addEventListener("click", () => toggleRecording(recordingOf(state.current)));
recordLength.value = localStorage.getItem("record-length") || "open";
recordLength.addEventListener("change", () => localStorage.setItem("record-length", recordLength.value));
recordingFormat.addEventListener("change", saveRecordingSettings);
recordingWake.addEventListener("change", saveRecordingSettings);
timeshiftHours.addEventListener("change", saveRecordingSettings);
void loadRecordingSettings().catch(() => {});
