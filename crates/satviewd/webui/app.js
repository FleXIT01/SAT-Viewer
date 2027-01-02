const state = {
  services: [],
  filter: "tv",
  search: "",
  status: null,
  current: null,
  player: null,
  epg: null,
  recording: false,
  panel: "epg",
  view: "live",
  now: new Map(),
  timers: [],
};

const el = (id) => document.getElementById(id);

const ui = {
  list: el("service-list"),
  count: el("service-count"),
  search: el("search"),
  message: el("message"),
  meter: el("signal-meter"),
  lock: el("status-lock"),
  signal: el("status-signal"),
  cam: el("status-cam"),
  playerInfo: el("status-player"),
  tabs: el("tabs"),
  subtabs: el("subtabs"),
  video: el("video"),
  overlay: el("player-overlay"),
  nowPlaying: el("now-playing"),
  stop: el("stop"),
  live: el("live"),
  fullscreen: el("fullscreen"),
  external: el("external"),
  epgList: el("epg-list"),
  epgTitle: el("epg-title"),
  epgHint: el("epg-hint"),
  timerList: el("timer-list"),
  recordingList: el("recording-list"),
  settingsForm: el("settings-form"),
  settingsHint: el("settings-hint"),
  settingsPaths: el("settings-paths"),
  doctorReport: el("doctor-report"),
  scanStored: el("scan-stored"),
  scanConfig: el("scan-config"),
};

async function runDoctor() {
  ui.settingsHint.textContent = "Prüfe Treiber, Firmware und Geräte …";
  try {
    const response = await fetch("/api/doctor");
    const payload = await response.json();
    ui.doctorReport.textContent = payload.report || "Kein Bericht";
    ui.doctorReport.classList.remove("hidden");
    ui.settingsHint.textContent = "Bericht siehe unten. Fehlende Punkte stehen unter „Nächste Schritte“.";
  } catch (error) {
    ui.settingsHint.textContent = `Prüfung fehlgeschlagen: ${error}`;
  }
}

function message(text, kind = "info") {
  ui.message.textContent = text;
  ui.message.dataset.kind = kind;
}

async function getJson(url, options) {
  const response = await fetch(url, options);
  if (!response.ok) {
    const text = await response.text();
    throw new Error(text || `HTTP ${response.status}`);
  }
  return response.json();
}

function concatBytes(a, b) {
  const out = new Uint8Array(a.length + b.length);
  out.set(a, 0);
  out.set(b, a.length);
  return out;
}

function base64ToBytes(b64) {
  const binary = atob(b64);
  const out = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    out[index] = binary.charCodeAt(index);
  }
  return out;
}

function formatTime(unix) {
  if (!unix) return "–";
  const date = new Date(unix * 1000);
  return date.toLocaleString("de-AT", {
    weekday: "short",
    day: "2-digit",
    month: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function formatDuration(seconds) {
  if (!seconds) return "";
  const minutes = Math.round(seconds / 60);
  return `${minutes} min`;
}

function visibleServices(includeHidden = false) {
  const needle = state.search.trim().toLowerCase();
  return state.services.filter((service) => {
    if (service.hidden && !includeHidden) return false;
    const inFilter =
      state.filter === "all" ||
      (state.filter === "tv" && service.tv) ||
      (state.filter === "radio" && service.radio) ||
      (state.filter === "favorites" && service.favorite);
    if (!inFilter) return false;
    if (!needle) return true;
    return (
      service.name.toLowerCase().includes(needle) ||
      (service.provider || "").toLowerCase().includes(needle)
    );
  });
}

function renderServices() {
  const services = visibleServices();
  ui.count.textContent = String(services.length);
  ui.list.innerHTML = "";
  if (services.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = "Keine Sender. Starte einen Suchlauf.";
    ui.list.appendChild(empty);
    return;
  }
  for (const [index, service] of services.entries()) {
    const row = document.createElement("div");
    row.className = "row";
    if (state.current && state.current.id === service.id) row.classList.add("active");

    const lcn = document.createElement("span");
    lcn.className = "lcn";
    lcn.textContent = String(index + 1);

    const star = document.createElement("button");
    star.className = `star${service.favorite ? " on" : ""}`;
    star.title = service.favorite ? "Aus Favoriten entfernen" : "Zu Favoriten";
    star.textContent = service.favorite ? "★" : "☆";
    star.addEventListener("click", async (event) => {
      event.stopPropagation();
      await updateServices({ ids: [service.id], favorite: !service.favorite });
    });

    const name = document.createElement("span");
    name.className = "name";
    name.textContent = service.name;
    const event = currentEvent(state.now.get(service.id));
    if (event) {
      const line = document.createElement("small");
      line.className = "on-now";
      line.textContent = `${clock(event.start_unix)} ${event.name}`;
      name.appendChild(line);
    }

    const badges = document.createElement("span");
    badges.className = "badges";
    if (service.scrambled) {
      const badge = document.createElement("span");
      badge.className = "badge cam";
      badge.textContent = "CAM";
      badges.appendChild(badge);
    }
    if (service.has_video && service.video_type !== 27) {
      const badge = document.createElement("span");
      badge.className = "badge";
      badge.textContent = "Extern";
      badge.title = "Der Browser kann dieses Bildformat nicht abspielen. Nutze VLC oder mpv.";
      badges.appendChild(badge);
    }
    if (service.radio) {
      const badge = document.createElement("span");
      badge.className = "badge";
      badge.textContent = "Radio";
      badges.appendChild(badge);
    }

    const play = document.createElement("button");
    play.className = "button play";
    play.textContent = "▶";
    play.title = "Wiedergabe";
    play.addEventListener("click", (event) => {
      event.stopPropagation();
      startPlayback(service);
    });

    row.append(lcn, star, name, badges, play);
    row.addEventListener("click", () => startPlayback(service));
    ui.list.appendChild(row);
  }
}

async function loadServices() {
  try {
    const payload = await getJson("/api/services?all=1");
    state.services = payload.services || [];
    renderServices();
    if (state.view === "channels") renderChannels();
    if (state.view === "guide") renderGuide();
    if (state.current) {
      const refreshed = state.services.find((service) => service.id === state.current.id);
      if (refreshed) state.current = refreshed;
    }
  } catch (error) {
    message(`Senderliste nicht ladbar: ${error}`, "error");
  }
}

const TIMESHIFT_SECONDS = 60;
const MAX_PENDING_FRAGMENTS = 256;

function bufferedRange() {
  const ranges = ui.video.buffered;
  if (!ranges.length) return null;
  const last = ranges.length - 1;
  return { start: ranges.start(last), end: ranges.end(last) };
}

// Lost packets leave a hole in the buffer, at which the browser would wait forever.
function skipGap() {
  const { buffered, currentTime } = ui.video;
  for (let index = 0; index < buffered.length; index += 1) {
    if (currentTime >= buffered.start(index) && currentTime < buffered.end(index) - 0.1) return;
    if (buffered.start(index) > currentTime) {
      if (index > 0) ui.video.currentTime = buffered.start(index) + 0.01;
      return;
    }
  }
}

function attachBuffer(mediaSource, mime, player) {
  const sourceBuffer = mediaSource.addSourceBuffer(mime);
  const queue = [];
  let retainedSeconds = TIMESHIFT_SECONDS;

  const fail = () => interrupt(player, "Der Browser konnte den Live-Puffer nicht fortsetzen.");

  const trim = (seconds) => {
    const ranges = sourceBuffer.buffered;
    if (!ranges.length) return false;
    const cutoff = ranges.end(ranges.length - 1) - seconds;
    if (cutoff - ranges.start(0) < 2) return false;
    sourceBuffer.remove(0, cutoff);
    return true;
  };

  const pump = () => {
    if (state.player !== player || sourceBuffer.updating) return;
    try {
      if (trim(retainedSeconds) || !queue.length) return;
      sourceBuffer.appendBuffer(queue[0]);
      queue.shift();
    } catch (error) {
      if (error.name === "QuotaExceededError" && retainedSeconds > 10) {
        retainedSeconds = Math.max(10, Math.floor(retainedSeconds / 2));
        if (trim(retainedSeconds)) return;
      }
      fail();
    }
  };

  sourceBuffer.addEventListener("updateend", () => {
    if (state.player !== player) return;
    skipGap();
    const ranges = ui.video.buffered;
    ui.live.disabled = !ranges.length;
    if (ranges.length && ui.video.readyState > 0 && ui.video.currentTime < ranges.start(0)) {
      ui.video.currentTime = ranges.start(0);
    }
    pump();
  });
  sourceBuffer.addEventListener("error", fail);

  return (fragment) => {
    if (state.player !== player) return;
    if (queue.length >= MAX_PENDING_FRAGMENTS) {
      fail();
      return;
    }
    queue.push(fragment);
    pump();
  };
}

// Ends this connection. startPlayback then decides whether to connect again.
function interrupt(player, reason) {
  if (state.player !== player) return;
  player.failure = reason;
  player.controller.abort();
}

function stopPlayback() {
  stopPicture();
  if (state.player) {
    try {
      state.player.controller.abort();
    } catch (error) {
      /* abgebrochen */
    }
    if (state.player.url) URL.revokeObjectURL(state.player.url);
    state.player = null;
  }
  ui.video.pause();
  ui.video.removeAttribute("src");
  ui.video.load();
  ui.overlay.classList.remove("hidden");
  ui.stop.disabled = true;
  ui.live.disabled = true;
  ui.fullscreen.disabled = true;
  ui.external.disabled = !state.current;
  ui.nowPlaying.textContent = "–";
}

const RECONNECT_ATTEMPTS = 5;

async function startPlayback(service, attempt = 0) {
  stopPlayback();
  state.current = service;
  renderServices();
  ui.external.disabled = false;
  const controller = new AbortController();
  const player = { controller, url: null };
  state.player = player;
  ui.stop.disabled = false;
  player.loadEpg = () => {
    player.loadEpg = () => {};
    if (attempt === 0) void loadEpg(service);
  };
  if (attempt === 0) {
    state.epg?.abort();
    ui.epgTitle.textContent = `Programm – ${service.name}`;
    ui.epgHint.textContent = "Das Programm folgt nach dem Bild.";
    ui.epgList.innerHTML = "";
  }

  if (!window.MediaSource) {
    message(
      "Dieser Browser unterstützt Media Source Extensions nicht. Öffne den Stream in mpv oder VLC.",
      "error",
    );
    stopPlayback();
    player.loadEpg();
    return;
  }

  message(`Verbinde mit ${service.name} …`);

  try {
    await playStream(service, player);
  } catch (error) {
    if (!controller.signal.aborted) message(String(error.message || error), "error");
  }
  // Another channel or the stop button has replaced this player.
  if (state.player !== player) return;
  if (player.failure) message(player.failure, "error");
  player.loadEpg();
  if (!player.startedAt && attempt === 0) {
    stopPlayback();
    return;
  }
  // A minute of undisturbed playback counts as a fresh start.
  const next = player.startedAt && Date.now() - player.startedAt > 60000 ? 1 : attempt + 1;
  if (next > RECONNECT_ATTEMPTS) {
    stopPlayback();
    return;
  }
  message(`Empfang unterbrochen. Neuer Versuch ${next} von ${RECONNECT_ATTEMPTS} …`, "warn");
  await new Promise((resolve) => setTimeout(resolve, 1500));
  if (state.player === player) void startPlayback(service, next);
}

// The server notices a closed stream or a finished EPG query with a delay.
async function fetchWhenTunerIsFree(url, options) {
  for (let attempt = 0; ; attempt += 1) {
    const response = await fetch(url, options);
    if (response.status !== 409 || attempt === 40) return response;
    await response.body?.cancel();
    await new Promise((resolve) => setTimeout(resolve, 200));
    options.signal?.throwIfAborted();
  }
}

async function playStream(service, player) {
  const { controller } = player;
  const response = await fetchWhenTunerIsFree(`/mse/${service.id}`, { signal: controller.signal });
  if (!response.ok) throw new Error(await response.text());
  if (!response.body) throw new Error("Der Browser liefert keinen Streaming-Rumpf.");
  const reader = response.body.getReader();
  let buffer = new Uint8Array(0);
  let header = null;
  while (!header) {
    const { value, done } = await reader.read();
    if (done) {
      message("Der Stream endete, bevor der Medienkopf kam.", "error");
      return;
    }
    buffer = concatBytes(buffer, value);
    const newline = buffer.indexOf(10);
    if (newline >= 0) {
      const text = new TextDecoder().decode(buffer.slice(0, newline));
      try {
        header = JSON.parse(text);
      } catch (error) {
        message("Medienkopf nicht lesbar.", "error");
        return;
      }
      buffer = buffer.slice(newline + 1);
    }
  }
  if (!header.video && !header.audio) {
    message("Der Sender liefert kein auswertbares Bild/Ton (verschlüsselt ohne CAM?).", "error");
    return;
  }
  if (header.video && !MediaSource.isTypeSupported(header.video.mime)) {
    throw new Error(`Browser unterstützt ${header.video.mime} nicht. Stream-Adresse für VLC kopieren.`);
  }
  const unsupportedAudio = header.audio && !MediaSource.isTypeSupported(header.audio.mime);
  if (unsupportedAudio && !header.video) throw new Error("Browser unterstützt das Audioformat nicht.");
  if (unsupportedAudio) header.audio = null;

  const mediaSource = new MediaSource();
  player.url = URL.createObjectURL(mediaSource);
  ui.video.src = player.url;
  await new Promise((resolve) => {
    mediaSource.addEventListener("sourceopen", resolve, { once: true, signal: controller.signal });
    controller.signal.addEventListener("abort", resolve, { once: true });
  });
  if (controller.signal.aborted) return;

  const buffers = {};
  if (header.video) {
    buffers[0] = attachBuffer(mediaSource, header.video.mime, player);
    buffers[0](base64ToBytes(header.video.init));
  }
  if (header.audio) {
    buffers[1] = attachBuffer(mediaSource, header.audio.mime, player);
    buffers[1](base64ToBytes(header.audio.init));
  }

  player.startedAt = Date.now();
  player.interlaced = Boolean(header.video?.interlaced);
  if (header.video) startPicture(ui.video, el("picture"), player.interlaced);
  ui.overlay.classList.add("hidden");
  ui.stop.disabled = false;
  ui.fullscreen.disabled = false;
  const resolution = header.video ? `${header.video.width}×${header.video.height}` : "Radio";
  ui.nowPlaying.textContent = `${service.name} · ${resolution}`;
  if (unsupportedAudio) {
    message("Bild ohne Ton. Das Audioformat wird vom Browser nicht unterstützt.", "warn");
  } else {
    message(`Wiedergabe läuft: ${service.name}`, "ok");
  }
  player.loadEpg();
  // The promise resolves only after appending media below.
  void ui.video.play().catch(() => {
    /* Autoplay kann blockiert sein; der Nutzer startet mit Play. */
  });

  let pending = buffer;
  try {
    for (;;) {
      while (pending.length >= 5) {
        const tag = pending[0];
        const length =
          (pending[1] << 24) | (pending[2] << 16) | (pending[3] << 8) | pending[4];
        if (pending.length < 5 + length) break;
        const payload = pending.slice(5, 5 + length);
        pending = pending.slice(5 + length);
        const target = buffers[tag];
        if (target) target(payload);
      }
      const { value, done } = await reader.read();
      if (done) {
        message("Der Stream wurde beendet. Kein Empfang mehr oder eine geplante Aufnahme beginnt.", "warn");
        break;
      }
      pending = concatBytes(pending, value);
    }
  } catch (error) {
    if (!controller.signal.aborted) {
      message(`Wiedergabe unterbrochen: ${error}`, "error");
    }
  }
}

async function playExternal() {
  if (!state.current) return;
  const id = state.current.id;
  stopPlayback();
  if (!state.status?.player) {
    const url = new URL(`/stream/${id}`, window.location.href).href;
    try {
      await navigator.clipboard.writeText(url);
      message("Stream-Adresse kopiert. Öffne sie in VLC oder mpv.", "ok");
    } catch (error) {
      window.prompt("Stream-Adresse für VLC oder mpv", url);
    }
    return;
  }
  try {
    const payload = await getJson(`/api/play?id=${id}`, { method: "POST" });
    if (payload.ok) {
      message(`Externer Player gestartet: ${payload.player}`, "ok");
    } else {
      message(payload.error || "Player konnte nicht gestartet werden", "error");
    }
  } catch (error) {
    message(`Player-Start fehlgeschlagen: ${error}`, "error");
  }
}

const MAX_RECORDING_SECONDS = 4 * 3600;

function showRecording(active) {
  recordButton.textContent = active ? "Aufnahme stoppen" : "Aufnehmen";
  if (active && !state.recording) message("Aufnahme läuft", "warn");
  if (!active && state.recording) {
    message("Aufnahme beendet", "ok");
    void loadRecordings();
  }
  state.recording = active;
}

async function toggleRecording() {
  recordButton.disabled = true;
  try {
    if (state.recording) {
      await getJson("/api/record/stop", { method: "POST" });
      message("Aufnahme wird beendet …");
    } else {
      await recordCurrent();
    }
  } catch (error) {
    message(`Aufnahme: ${error.message || error}`, "error");
  } finally {
    recordButton.disabled = false;
    void loadStatus();
  }
}

async function recordCurrent() {
  if (!state.current) {
    message("Wähle zuerst einen Sender.", "warn");
    return;
  }
  const { id } = state.current;
  stopPlayback();
  message("Starte Aufnahme …");
  try {
    const response = await fetchWhenTunerIsFree(
      `/api/record?id=${id}&seconds=${MAX_RECORDING_SECONDS}`,
      { method: "POST" },
    );
    const payload = await response.json();
    if (payload.ok) {
      showRecording(true);
      message(`Aufnahme läuft, höchstens vier Stunden: ${payload.file}`, "ok");
      await loadRecordings();
    } else {
      message(payload.error || "Aufnahme nicht gestartet", "error");
    }
  } catch (error) {
    message(`Aufnahme fehlgeschlagen: ${error}`, "error");
  }
}

async function loadEpg(service) {
  state.epg?.abort();
  state.epg = new AbortController();
  const { signal } = state.epg;
  ui.epgTitle.textContent = `Programm – ${service.name}`;
  ui.epgHint.textContent = "Lade Programm …";
  ui.epgList.innerHTML = "";
  try {
    for (;;) {
      const payload = await getJson(`/api/epg?id=${service.id}`, { signal });
      if (signal.aborted) return;
      if (payload.events.length || !payload.loading) {
        renderEpg(service, payload.events);
        // The first answer may come while the tables are still being received.
        if (!state.status?.epg?.running) return;
      }
      await new Promise((resolve) => setTimeout(resolve, 3000));
      if (signal.aborted) return;
    }
  } catch (error) {
    if (!signal.aborted) ui.epgHint.textContent = `Programm nicht ladbar: ${error.message || error}`;
  }
}

function renderEpg(service, events) {
  ui.epgHint.textContent = events.length
    ? `${events.length} Sendungen`
    : "Dieser Sender überträgt keine Programmdaten.";
  const { scrollTop } = ui.epgList;
  ui.epgList.innerHTML = "";
  for (const event of events) {
    const row = document.createElement("div");
    row.className = "row epg-row";
    const time = document.createElement("span");
    time.className = "epg-time";
    time.textContent = formatTime(event.start_unix);
    const title = document.createElement("button");
    title.className = "epg-name link";
    title.textContent = event.name || "(ohne Titel)";
    title.addEventListener("click", () => openEvent(service, event));
    const duration = document.createElement("span");
    duration.className = "epg-duration";
    duration.textContent = formatDuration(event.duration_seconds);
    const timer = document.createElement("button");
    timer.className = "button ghost small";
    timer.textContent = "Aufnehmen";
    timer.addEventListener("click", () => openTimerDialog(service, event));
    row.append(time, title, duration, timer);
    ui.epgList.appendChild(row);
  }
  ui.epgList.scrollTop = scrollTop;
}

const TIMER_STATUS = {
  planned: "geplant",
  running: "läuft",
  done: "fertig",
  failed: "fehlgeschlagen",
  cancelled: "abgebrochen",
};

const REPEATS = { daily: "täglich", weekdays: "Montag bis Freitag", weekly: "jede Woche" };

function renderSeries() {
  const list = el("series-list");
  el("series-section").hidden = !state.series.length;
  list.innerHTML = "";
  for (const series of state.series) {
    const row = document.createElement("div");
    row.className = "row epg-row series-row";
    const name = document.createElement("span");
    name.className = "epg-name";
    const channel = state.services.find((service) => service.id === series.service_id);
    name.textContent = `${series.title} – ${channel?.name || "unbekannter Sender"}`;
    const planned = state.timers.filter(
      (timer) => timer.series === series.id && timer.status === "planned",
    ).length;
    const count = document.createElement("span");
    count.className = "epg-duration";
    count.textContent = `${planned} geplant`;
    const remove = document.createElement("button");
    remove.className = "button ghost small";
    remove.textContent = "Löschen";
    remove.addEventListener("click", () => deleteSeries(series));
    row.append(name, count, remove);
    list.appendChild(row);
  }
}

async function loadTimers() {
  try {
    const payload = await getJson("/api/timers");
    const timers = payload.timers || [];
    state.timers = timers;
    state.series = payload.series || [];
    renderSeries();
    ui.timerList.innerHTML = "";
    if (timers.length === 0) {
      ui.timerList.innerHTML = '<div class="empty">Keine Timer geplant.</div>';
      return;
    }
    for (const timer of timers) {
      const row = document.createElement("div");
      row.className = "row epg-row";
      const time = document.createElement("span");
      time.className = "epg-time";
      time.textContent = formatTime(timer.start_unix);
      const name = document.createElement("span");
      name.className = "epg-name";
      const channel = timer.service || "unbekannter Sender";
      name.textContent = timer.name === channel ? channel : `${timer.name} – ${channel}`;
      const details = [
        REPEATS[timer.repeat],
        timer.series && "Serie",
        timer.conflicts.length && `überschneidet sich mit ${timer.conflicts.join(", ")}`,
      ].filter(Boolean);
      if (details.length) {
        const line = document.createElement("small");
        line.className = "on-now";
        line.textContent = details.join(" · ");
        name.appendChild(line);
      }
      name.title = `${formatDuration(timer.duration_seconds)}${timer.note ? ` · ${timer.note}` : ""}`;
      const status = document.createElement("span");
      status.className = "epg-duration";
      status.textContent = TIMER_STATUS[timer.status] || timer.status;
      if (timer.note) status.title = timer.note;
      const remove = document.createElement("button");
      remove.className = "button ghost small";
      remove.textContent = "Löschen";
      remove.addEventListener("click", () => deleteTimer(timer));
      row.append(time, name, status, remove);
      ui.timerList.appendChild(row);
    }
  } catch (error) {
    ui.timerList.innerHTML = `<div class="empty">Timer nicht ladbar: ${error}</div>`;
  }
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
    for (const file of files) {
      const row = document.createElement("div");
      row.className = "row epg-row";
      const name = document.createElement("span");
      name.className = "epg-name";
      name.textContent = file.name;
      name.title = file.name;
      const time = document.createElement("span");
      time.className = "epg-time";
      time.textContent = formatTime(file.modified_unix);
      const size = document.createElement("span");
      size.className = "epg-duration";
      size.textContent = `${(file.size / (1024 * 1024)).toFixed(1)} MB`;
      const download = document.createElement("a");
      download.className = "button ghost small";
      download.href = `/api/recordings/download?file=${encodeURIComponent(file.name)}`;
      download.download = file.name;
      download.textContent = "Herunterladen";
      const remove = document.createElement("button");
      remove.className = "button ghost small";
      remove.textContent = "Löschen";
      remove.addEventListener("click", () => deleteRecording(file.name));
      const actions = document.createElement("span");
      actions.className = "badges";
      actions.append(download, remove);
      row.append(time, name, size, actions);
      ui.recordingList.appendChild(row);
    }
  } catch (error) {
    ui.recordingList.textContent = `Aufnahmen nicht ladbar: ${error}`;
  }
}

async function deleteRecording(name) {
  if (!window.confirm(`„${name}“ endgültig löschen?`)) return;
  try {
    await getJson(`/api/recordings/delete?file=${encodeURIComponent(name)}`, { method: "POST" });
  } catch (error) {
    message(error.message || String(error), "error");
  }
  await loadRecordings();
}

function fillSettings(payload) {
  const config = payload.config;
  const form = ui.settingsForm;
  form.adapter.value = config.adapter;
  form.frontend.value = config.frontend;
  form.demux_base.value = config.demux_base;
  form.dvr.value = config.dvr;
  form.lnb_low_band_hz.value = config.lnb.low_band_hz;
  form.lnb_high_band_hz.value = config.lnb.high_band_hz;
  form.lnb_switch_hz.value = config.lnb.switch_hz;
  form.player_command.value = config.player.command || "";
  form.http_port.value = config.http.port;
  form.http_bind.value = config.http.bind;
  ui.settingsPaths.innerHTML = [
    `Konfiguration: ${payload.config_path}`,
    `Senderdatenbank: ${payload.database_path}`,
    `Timer: ${payload.timers_path}`,
    `Aufnahmen: ${payload.recordings_dir}`,
  ]
    .map((line) => `<div>${line}</div>`)
    .join("");
  state.configPayload = payload;
}

async function loadSettings() {
  try {
    const payload = await getJson("/api/config");
    fillSettings(payload);
    ui.settingsHint.textContent = "Änderungen werden sofort gespeichert.";
  } catch (error) {
    ui.settingsHint.textContent = `Einstellungen nicht ladbar: ${error}`;
  }
}

async function saveSettings(event) {
  event.preventDefault();
  if (!state.configPayload) return;
  const config = JSON.parse(JSON.stringify(state.configPayload.config));
  const form = ui.settingsForm;
  config.adapter = Number(form.adapter.value);
  config.frontend = Number(form.frontend.value);
  config.demux_base = Number(form.demux_base.value);
  config.dvr = Number(form.dvr.value);
  config.lnb.low_band_hz = Number(form.lnb_low_band_hz.value);
  config.lnb.high_band_hz = Number(form.lnb_high_band_hz.value);
  config.lnb.switch_hz = Number(form.lnb_switch_hz.value);
  config.player.command = form.player_command.value ? form.player_command.value : null;
  config.http.port = Number(form.http_port.value);
  config.http.bind = form.http_bind.value || "127.0.0.1";
  try {
    const payload = await getJson("/api/config", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(config),
    });
    if (payload.ok) {
      ui.settingsHint.textContent = payload.restart_required
        ? "Gespeichert. Port-Änderungen greifen nach einem Neustart des Daemons."
        : "Gespeichert.";
      await loadSettings();
    } else {
      ui.settingsHint.textContent = payload.error || "Speichern fehlgeschlagen";
    }
  } catch (error) {
    ui.settingsHint.textContent = `Speichern fehlgeschlagen: ${error}`;
  }
}

async function loadStatus() {
  try {
    const payload = await getJson("/api/status");
    state.status = payload;
    showRecording(payload.recording);
    showScan(payload.scan);
    if (state.view === "guide") renderGuideStatus();
    if (payload.lock) {
      ui.lock.textContent = payload.lock.lock ? "vorhanden" : "kein Lock";
      const snr = payload.lock.snr;
      const strength = payload.lock.signal_strength;
      ui.signal.textContent =
        snr !== null && snr !== undefined
          ? `${snr.toFixed(1)} dB`
          : strength !== null && strength !== undefined
            ? `${strength.toFixed(0)} %`
            : "–";
      ui.meter.style.width = `${Math.max(0, Math.min(100, strength || 0))}%`;
    } else {
      ui.lock.textContent = "–";
      ui.signal.textContent = "–";
      ui.meter.style.width = "0%";
    }
    const cam = (payload.cam || [])[0];
    ui.cam.textContent = cam
      ? cam.module_ready
        ? "bereit"
        : cam.module_present
          ? "gesteckt, nicht bereit"
          : "kein Modul"
      : "kein CI-Slot";
    ui.playerInfo.textContent = payload.player || "nicht gefunden";
    ui.external.textContent = payload.player ? "Im externen Player" : "Stream-Adresse kopieren";
  } catch (error) {
    /* Statusabfrage ist unkritisch */
  }
}

async function scan(mode) {
  stopPlayback();
  try {
    await getJson(`/api/scan?mode=${mode}`, { method: "POST" });
    showScan({ running: true });
    void followScan();
  } catch (error) {
    channelMessage(`Suchlauf fehlgeschlagen: ${error.message || error}`);
  }
}

async function followScan() {
  while (state.scanning) {
    await new Promise((resolve) => setTimeout(resolve, 1000));
    await loadStatus();
  }
}

// Collects the digits of a channel number.
function enterNumber(digit) {
  clearTimeout(state.numberTimer);
  state.number = `${state.number || ""}${digit}`.slice(0, 4);
  const service = visibleServices()[Number(state.number) - 1];
  const entry = el("number-entry");
  entry.hidden = false;
  entry.textContent = `${state.number} ${service ? service.name : ""}`;
  state.numberTimer = setTimeout(() => {
    entry.hidden = true;
    state.number = "";
    if (service) void startPlayback(service);
  }, 1500);
}

function showView(name) {
  state.view = name;
  for (const button of el("views").querySelectorAll(".tab")) {
    button.classList.toggle("active", button.dataset.view === name);
  }
  for (const view of ["live", "guide", "channels"]) {
    el(`view-${view}`).classList.toggle("hidden", view !== name);
  }
  if (name === "guide") void loadGuide(guide.day === 0 ? "now" : "evening");
  if (name === "channels") renderChannels();
}

function renderSelection() {
  renderServices();
  if (state.view === "guide") renderGuide();
  if (state.view === "channels") renderChannels();
}

function switchChannel(step) {
  const services = visibleServices();
  if (!services.length) return;
  const index = services.findIndex((service) => service.id === state.current?.id);
  const next = index < 0 ? 0 : (index + step + services.length) % services.length;
  void startPlayback(services[next]);
}

async function shutDown() {
  const planned = state.timers.filter((timer) => timer.status === "planned").length;
  const warnings = [];
  if (state.recording) warnings.push("Die laufende Aufnahme endet.");
  if (planned) warnings.push(`${planned} geplante Aufnahmen starten erst, wenn SAT-Viewer wieder läuft.`);
  if (!window.confirm(["SAT-Viewer beenden?", ...warnings].join("\n"))) return;
  stopPlayback();
  try {
    await getJson("/api/shutdown", { method: "POST" });
    clearInterval(statusTimer);
    clearInterval(nowTimer);
    document.body.innerHTML =
      '<div class="empty">SAT-Viewer ist beendet. Du kannst diese Seite schließen.</div>';
  } catch (error) {
    message(`Beenden fehlgeschlagen: ${error.message || error}`, "error");
  }
}

function showPanel(name) {
  state.panel = name;
  for (const button of ui.subtabs.querySelectorAll(".subtab")) {
    button.classList.toggle("active", button.dataset.panel === name);
  }
  for (const panel of document.querySelectorAll(".subpanel")) {
    panel.classList.toggle("hidden", panel.id !== `panel-${name}`);
  }
  if (name === "timers") loadTimers();
  if (name === "recordings") loadRecordings();
  if (name === "settings") loadSettings();
}

ui.tabs.addEventListener("click", (event) => {
  const target = event.target.closest(".tab");
  if (!target) return;
  state.filter = target.dataset.filter;
  for (const tab of ui.tabs.querySelectorAll(".tab")) {
    tab.classList.toggle("active", tab === target);
  }
  renderSelection();
});

ui.subtabs.addEventListener("click", (event) => {
  const target = event.target.closest(".subtab");
  if (!target) return;
  showPanel(target.dataset.panel);
});

ui.search.addEventListener("input", () => {
  state.search = ui.search.value;
  renderSelection();
});

ui.stop.addEventListener("click", stopPlayback);
ui.live.addEventListener("click", () => {
  const range = bufferedRange();
  if (!range) return;
  ui.video.currentTime = Math.max(range.start, range.end - 0.5);
  void ui.video.play().catch(() => {});
});
ui.external.addEventListener("click", playExternal);
ui.fullscreen.addEventListener("click", () => {
  if (document.fullscreenElement) void document.exitFullscreen();
  else void document.querySelector(".player-frame").requestFullscreen();
});
const playerFrame = document.querySelector(".player-frame");
let controlsTimer = 0;
playerFrame.addEventListener("mousemove", () => {
  playerFrame.classList.add("controls");
  clearTimeout(controlsTimer);
  controlsTimer = setTimeout(() => playerFrame.classList.remove("controls"), 2500);
});
ui.settingsForm.addEventListener("submit", saveSettings);
el("settings-reload").addEventListener("click", loadSettings);
el("settings-doctor").addEventListener("click", runDoctor);
ui.scanStored.addEventListener("click", () => scan("stored"));
ui.scanConfig.addEventListener("click", () => scan("config"));
ui.video.addEventListener("waiting", skipGap);
el("sharpen").checked = sharpeningWanted();
el("sharpen").addEventListener("change", (event) => {
  localStorage.setItem("sharpen", event.target.checked ? "1" : "0");
  stopPicture();
  if (state.player?.startedAt) startPicture(ui.video, el("picture"), state.player.interlaced);
});
ui.video.addEventListener("error", () => {
  if (!state.player) return;
  interrupt(
    state.player,
    ui.video.error?.message || "Der Browser konnte den Videodatenstrom nicht übernehmen.",
  );
});

const recordButton = document.createElement("button");
recordButton.className = "button ghost";
recordButton.textContent = "Aufnehmen";
recordButton.addEventListener("click", toggleRecording);
document.querySelector(".player-controls").appendChild(recordButton);

if (location.hash.replace("#", "") === "einstellungen") {
  showPanel("settings");
}

el("views").addEventListener("click", (event) => {
  const target = event.target.closest(".tab");
  if (target) showView(target.dataset.view);
});
el("previous").addEventListener("click", () => switchChannel(-1));
el("next").addEventListener("click", () => switchChannel(1));
document.addEventListener("keydown", (event) => {
  if (state.view !== "live" || event.target.closest?.("input, select, dialog")) return;
  if (/^[0-9]$/.test(event.key) && !event.ctrlKey && !event.altKey && !event.metaKey) {
    enterNumber(event.key);
    return;
  }
  if (event.key !== "PageUp" && event.key !== "PageDown") return;
  event.preventDefault();
  switchChannel(event.key === "PageUp" ? -1 : 1);
});
el("shutdown").addEventListener("click", shutDown);
el("guide-now").addEventListener("click", () => {
  guide.day = 0;
  void loadGuide("now");
});
el("guide-evening").addEventListener("click", () => scrollGuideTo("evening"));
el("guide-refresh").addEventListener("click", refreshGuide);
for (const button of document.querySelectorAll(".new-timer")) {
  button.addEventListener("click", () => openTimerDialog());
}
el("timer-form").addEventListener("submit", saveTimer);
el("timer-cancel").addEventListener("click", () => el("timer-dialog").close());
el("sort-usual").addEventListener("click", () =>
  sortServices(byUsualOrder, "Sortiert: ORF und österreichische Sender zuerst."),
);
el("sort-name").addEventListener("click", () => sortServices(byName, "Nach Name sortiert."));
el("hide-unusable").addEventListener("click", hideUnusable);
el("show-hidden").addEventListener("change", renderChannels);
el("select-all").addEventListener("change", (event) => {
  selection.ids = new Set(event.target.checked ? managedServices().map((service) => service.id) : []);
  renderChannels();
});
el("selection-favorite").addEventListener("click", () => changeSelection({ favorite: true }));
el("selection-unfavorite").addEventListener("click", () => changeSelection({ favorite: false }));
el("selection-hide").addEventListener("click", () => changeSelection({ hidden: true }));
el("selection-show").addEventListener("click", () => changeSelection({ hidden: false }));
el("selection-move").addEventListener("click", moveSelection);
el("scan-stop").addEventListener("click", async () => {
  await getJson("/api/scan/stop", { method: "POST" }).catch(() => {});
  channelMessage("Suchlauf wird abgebrochen …");
});
el("series-cancel").addEventListener("click", () => el("series-dialog").close());
el("guide-search").addEventListener("input", () => {
  clearTimeout(guide.searchTimer);
  guide.searchTimer = setTimeout(searchGuide, 300);
});

void loadServices().then(loadNow);
void loadStatus().then(() => checkQuietly(state.status?.commit));
loadTimers();
el("update").addEventListener("click", update);
const statusTimer = setInterval(loadStatus, 5000);
const nowTimer = setInterval(() => {
  void loadNow();
  if (state.view === "guide") void loadGuide();
  if (state.panel === "timers") void loadTimers();
}, 30000);
