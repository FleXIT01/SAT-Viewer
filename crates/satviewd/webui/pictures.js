"use strict";

// Several pictures at once. The first one is the normal player, the others are
// small players for channels of the same frequency and for recordings.

const MAX_PICTURES = 4;

const pictures = {
  box: el("pictures"),
  main: document.querySelector(".player-frame"),
  tiles: [],
  /** The cell shown large. */
  big: null,
  /** The cell whose sound is on. */
  loud: null,
  order: [],
};
pictures.big = pictures.main;
pictures.loud = pictures.main;
pictures.order = [pictures.main];

/** One tuner receives one frequency, with all channels on it. */
function sameFrequency(one, other) {
  return (
    one.polarization === other.polarization &&
    Math.abs(one.frequency_hz - other.frequency_hz) <= 2_000_000
  );
}

/** Channels that the tuner has to provide now. */
function channelsInUse() {
  const channels = pictures.tiles.map((tile) => tile.service).filter(Boolean);
  if (state.player && !state.player.recording && state.current) channels.push(state.current);
  for (const recording of state.recordings) {
    const service = state.services.find((known) => known.id === recording.service_id);
    if (service) channels.push(service);
  }
  return channels;
}

function cellName(cell) {
  if (cell !== pictures.main) return cell.tile.name;
  if (state.player?.recording) return recordingTitle(state.player.recording);
  return state.current?.name || "";
}

function cellVideo(cell) {
  return cell === pictures.main ? ui.video : cell.tile.video;
}

function setLoud(cell) {
  pictures.loud = cell;
  for (const other of pictures.order) cellVideo(other).muted = other !== cell;
  arrangePictures();
}

function setBig(cell) {
  pictures.big = cell;
  arrangePictures();
}

/** A bar above each picture, visible with more than one. */
function addBar(cell, close) {
  const bar = document.createElement("div");
  bar.className = "picture-bar";
  bar.draggable = true;
  bar.title = "Zum Umordnen auf ein anderes Bild ziehen";
  const name = document.createElement("span");
  name.className = "picture-name";
  const button = (text, title, action) => {
    const made = document.createElement("button");
    made.className = "button ghost small";
    made.textContent = text;
    made.title = title;
    made.setAttribute("aria-label", title);
    made.addEventListener("click", action);
    return made;
  };
  cell.sound = button("🔇", "Diesen Ton hören", () => setLoud(cell));
  cell.enlarge = button("⤢", "Groß zeigen", () => setBig(cell));
  cell.title_ = name;
  bar.append(name, cell.sound, cell.enlarge, button("✕", "Bild schließen", close));
  bar.addEventListener("dragstart", (event) => {
    pictures.dragged = cell;
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", name.textContent);
  });
  cell.addEventListener("dragover", (event) => {
    if (pictures.dragged) event.preventDefault();
  });
  cell.addEventListener("drop", (event) => {
    event.preventDefault();
    swapCells(pictures.dragged, cell);
    pictures.dragged = null;
  });
  cell.append(bar);
}

function swapCells(one, other) {
  if (!one || one === other) return;
  const { order } = pictures;
  const [first, second] = [order.indexOf(one), order.indexOf(other)];
  [order[first], order[second]] = [other, one];
  // With one large picture, its place counts more than the order.
  if (pictures.big === one) pictures.big = other;
  else if (pictures.big === other) pictures.big = one;
  arrangePictures();
}

function arrangePictures() {
  const several = pictures.tiles.length > 0;
  const mainIsIdle = several && !state.player;
  pictures.main.classList.toggle("idle", mainIsIdle);
  const shown = pictures.order.filter((cell) => cell !== pictures.main || !mainIsIdle);
  if (!shown.includes(pictures.big)) pictures.big = shown[0];
  pictures.box.dataset.layout = several ? el("layout").value : "single";
  pictures.box.dataset.count = String(shown.length);
  el("layout-choice").hidden = !several;
  let small = 0;
  for (const cell of shown) {
    const isBig = cell === pictures.big;
    cell.classList.toggle("big", isBig);
    cell.classList.toggle("loud", cell === pictures.loud);
    cell.style.order = String(pictures.order.indexOf(cell));
    if (!isBig) {
      cell.style.setProperty("--place", String(small));
      small += 1;
    }
    cell.title_.textContent = cellName(cell);
    cell.sound.textContent = cell === pictures.loud ? "🔊" : "🔇";
  }
  ui.stop.disabled = !several && !state.player;
  ui.fullscreen.disabled = !several && !state.player?.startedAt;
}

function closeTile(tile) {
  const index = pictures.tiles.indexOf(tile);
  if (index < 0) return;
  pictures.tiles.splice(index, 1);
  pictures.order.splice(pictures.order.indexOf(tile.cell), 1);
  tile.controller.abort();
  tile.video.removeAttribute("src");
  tile.video.load();
  if (tile.url) URL.revokeObjectURL(tile.url);
  tile.cell.remove();
  if (pictures.loud === tile.cell) {
    setLoud(state.player || !pictures.tiles.length ? pictures.main : pictures.tiles[0].cell);
  } else {
    arrangePictures();
  }
}

function closeTiles() {
  for (const tile of [...pictures.tiles]) closeTile(tile);
}

/** Another frequency ends the pictures of the previous one. */
function makeRoomFor(service) {
  for (const tile of [...pictures.tiles]) {
    if (tile.service && !sameFrequency(tile.service, service)) closeTile(tile);
  }
}

/** Shows a channel or a recording next to the others. */
function addPicture(source) {
  const service = source.frequency_hz ? source : null;
  const name = service ? service.name : source.info.title || recordingTitle(source.name);
  if (!state.player && !pictures.tiles.length) {
    if (service) void startPlayback(service);
    else void playRecording(source);
    return;
  }
  if (pictures.order.length - (state.player ? 0 : 1) >= MAX_PICTURES) {
    message(`Mehr als ${MAX_PICTURES} Bilder gehen nicht gleichzeitig.`, "warn");
    return;
  }
  const other = service && channelsInUse().find((used) => !sameFrequency(used, service));
  if (other) {
    message(
      `${name} liegt auf einer anderen Frequenz als ${other.name}. Die Box empfängt nur eine Frequenz auf einmal.`,
      "warn",
    );
    return;
  }
  const video = document.createElement("video");
  video.playsInline = true;
  video.disableRemotePlayback = true;
  video.muted = true;
  const cell = document.createElement("div");
  cell.className = "picture-cell";
  cell.append(video);
  const tile = { service, file: service ? null : source, name, cell, video, controller: new AbortController() };
  cell.tile = tile;
  addBar(cell, () => closeTile(tile));
  video.addEventListener("dblclick", () => setBig(cell));
  pictures.tiles.push(tile);
  pictures.order.push(cell);
  pictures.box.append(cell);
  arrangePictures();
  void runTile(tile);
}

async function runTile(tile) {
  const { signal } = tile.controller;
  for (let attempt = 0; attempt < 6; attempt += 1) {
    const started = Date.now();
    try {
      if (tile.file?.name.endsWith(".mp4")) {
        tile.video.controls = true;
        tile.video.src = `/api/recordings/download?file=${encodeURIComponent(tile.file.name)}`;
        await tile.video.play();
        return;
      }
      await playTile(tile, signal);
      if (tile.file) return;
      tile.problem = "Verbindung beendet";
    } catch (error) {
      tile.problem = error.message || String(error);
    }
    if (signal.aborted) return;
    if (Date.now() - started > 60_000) attempt = 0;
    await pause(1500);
    if (signal.aborted) return;
  }
  message(`${tile.name}: ${tile.problem}`, "error");
  closeTile(tile);
}

async function playTile(tile, signal) {
  const { video, service, file } = tile;
  const address = service
    ? `/mse/${service.id}`
    : `/mse/recording?file=${encodeURIComponent(file.name)}&start=${file.info.position || 0}`;
  const response = await fetchWhenTunerIsFree(address, { signal });
  if (!response.ok) throw new Error(await response.text());
  const parts = mediaParts(response);
  const header = (await parts.next()).value;
  const mediaSource = new MediaSource();
  if (tile.url) URL.revokeObjectURL(tile.url);
  tile.url = URL.createObjectURL(mediaSource);
  video.src = tile.url;
  await new Promise((resolve) => {
    mediaSource.addEventListener("sourceopen", resolve, { once: true });
    signal.addEventListener("abort", resolve, { once: true });
  });
  signal.throwIfAborted();
  const buffers = [header.video, header.audio].map((track) =>
    track && MediaSource.isTypeSupported(track.mime) ? mediaSource.addSourceBuffer(track.mime) : null,
  );
  if (header.video && !buffers[0]) throw new Error("Der Browser unterstützt dieses Bildformat nicht.");
  for (const [tag, track] of [header.video, header.audio].entries()) {
    if (!buffers[tag]) continue;
    buffers[tag].appendBuffer(base64ToBytes(track.init));
    await whenUpdated(buffers[tag]);
  }
  void video.play().catch(() => {});
  for await (const { tag, payload } of parts) {
    const sourceBuffer = buffers[tag];
    if (!sourceBuffer) continue;
    signal.throwIfAborted();
    sourceBuffer.appendBuffer(payload);
    await whenUpdated(sourceBuffer);
    const { buffered } = video;
    if (!buffered.length) continue;
    const end = () => buffered.end(buffered.length - 1);
    if (service) {
      // After a gap or a pause it goes on near the end.
      const last = buffered.start(buffered.length - 1);
      if (video.currentTime < last || end() - video.currentTime > 8) {
        video.currentTime = Math.max(last, end() - 2);
      }
    } else {
      if (video.currentTime < buffered.start(0)) video.currentTime = buffered.start(0);
      while (buffered.length && end() - video.currentTime > AHEAD_SECONDS) {
        await pause(250);
        signal.throwIfAborted();
      }
    }
    const own = sourceBuffer.buffered;
    if (own.length && own.start(0) < video.currentTime - 30) {
      await removeRange(sourceBuffer, 0, video.currentTime - 10);
    }
  }
}

addBar(pictures.main, () => stopPlayback());
ui.video.addEventListener("volumechange", () => {
  if (!ui.video.muted && pictures.loud !== pictures.main) setLoud(pictures.main);
});
el("layout").value = localStorage.getItem("layout") || "even";
el("layout").addEventListener("change", () => {
  localStorage.setItem("layout", el("layout").value);
  arrangePictures();
});
if (document.pictureInPictureEnabled) {
  const button = el("float");
  button.hidden = false;
  button.addEventListener("click", async () => {
    try {
      if (document.pictureInPictureElement) await document.exitPictureInPicture();
      else await cellVideo(pictures.loud).requestPictureInPicture();
    } catch (error) {
      message("Das schwebende Bild geht erst, wenn ein Sender läuft.", "warn");
    }
  });
}
