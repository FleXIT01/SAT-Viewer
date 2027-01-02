"use strict";

// Choice of sound and subtitles, and the teletext view.

const extras = {
  channel: "",
  tracks: [],
  /** PID of the sound the user has chosen, otherwise null. */
  audio: null,
  subtitle: "",
  teletext: new Teletext(),
  bitmap: null,
  /** Subtitles with the time they appear at, sorted by time. */
  cues: [],
  shown: null,
  page: 100,
  subpage: 0,
};

const LANGUAGES = { deu: "Deutsch", ger: "Deutsch", mul: "Originalton", qaa: "Originalton", qks: "Klare Sprache", mis: "Weitere Tonspur", und: "Ton" };

const subtitleBox = el("subtitles");
const teletextView = el("teletext");
const audioSelect = el("audio-track");
const subtitleSelect = el("subtitle-track");
const pageInput = el("teletext-page");

function languageName(code) {
  if (!code) return "Ton";
  if (LANGUAGES[code]) return LANGUAGES[code];
  try {
    return new Intl.DisplayNames(["de"], { type: "language" }).of(code);
  } catch (error) {
    return code;
  }
}

function audioName(track) {
  const name = languageName(track.language);
  if (track.role === "description") return `${name} (Audiodeskription)`;
  if (track.role === "clear_speech" && name !== "Klare Sprache") return `${name} (klare Sprache)`;
  return name;
}

/** Called before a channel or recording starts. */
function rememberChannel(name) {
  if (extras.channel === name) return;
  extras.channel = name;
  extras.audio = Number(localStorage.getItem(`audio:${name}`)) || null;
}

function audioQuery(separator) {
  return extras.audio ? `${separator}audio=${extras.audio}` : "";
}

function resetTracks() {
  Object.assign(extras, { tracks: [], teletext: new Teletext(), bitmap: null, cues: [], shown: null });
  subtitleBox.replaceChildren();
  for (const id of ["audio-choice", "subtitle-choice", "teletext-toggle", "hbbtv"]) el(id).hidden = true;
  showTeletext(false);
}

/** Takes a part of the stream that is neither picture nor sound. */
function takeExtras(tag, payload, offset = 0) {
  if (tag === 3) {
    takeTracks(JSON.parse(new TextDecoder().decode(payload)));
  } else if (tag === 2) {
    const view = new DataView(payload.buffer, payload.byteOffset);
    takeText(view.getUint16(8), payload.subarray(10), view.getFloat64(0) + offset);
  }
  return tag > 1;
}

function addOption(select, value, text, disabled = false) {
  const option = new Option(text, value);
  option.disabled = disabled;
  select.add(option);
}

function takeTracks({ tracks, hbbtv }) {
  extras.tracks = tracks;
  const sounds = tracks.filter((track) => track.kind === "audio");
  const playable = sounds.filter((track) => track.playable);
  audioSelect.replaceChildren();
  for (const track of playable) addOption(audioSelect, track.pid, audioName(track));
  for (const track of sounds.filter((other) => !other.playable)) {
    addOption(audioSelect, track.pid, `${audioName(track)}, Dolby (nur im externen Player)`, true);
  }
  const german = playable.find((track) => ["deu", "ger"].includes(track.language));
  const chosen = playable.find((track) => track.pid === extras.audio) || german || playable[0];
  if (chosen) audioSelect.value = chosen.pid;
  el("audio-choice").hidden = sounds.length < 2;

  subtitleSelect.replaceChildren();
  addOption(subtitleSelect, "", "aus");
  for (const track of tracks) {
    for (const page of track.pages.filter((other) => other.subtitle)) {
      const details = [page.hearing_impaired && "für Gehörlose", track.kind === "teletext" && `Seite ${page.page}`];
      const note = details.filter(Boolean).join(", ");
      addOption(subtitleSelect, `${track.pid}:${page.page}`, languageName(page.language) + (note ? ` (${note})` : ""));
    }
  }
  el("subtitle-choice").hidden = subtitleSelect.options.length < 2;
  // The choice "on" holds for all channels, the page differs.
  if (localStorage.getItem("subtitles") === "on") subtitleSelect.selectedIndex = 1;
  chooseSubtitle();

  el("teletext-toggle").hidden = !tracks.some((track) => track.kind === "teletext");
  const link = el("hbbtv");
  link.hidden = !hbbtv;
  if (hbbtv) link.href = hbbtv;
  extras.teletext.onPage = takePage;
}

function chooseSubtitle() {
  const value = subtitleSelect.selectedIndex > 0 ? subtitleSelect.value : "";
  if (value === extras.subtitle && extras.bitmap) return;
  extras.subtitle = value;
  extras.cues = [];
  extras.shown = null;
  subtitleBox.replaceChildren();
  const [pid, page] = value.split(":").map(Number);
  const track = extras.tracks.find((other) => other.pid === pid);
  extras.bitmap = track?.kind === "subtitle" ? { pid, decoder: new DvbSubtitles(page) } : null;
}

function takeText(pid, data, time) {
  const track = extras.tracks.find((other) => other.pid === pid);
  if (track?.kind === "teletext") {
    extras.teletext.push(data, time);
  } else if (extras.bitmap?.pid === pid) {
    const picture = extras.bitmap.decoder.push(data);
    if (picture) addCue({ time, until: time + (picture.timeout || 30), picture });
  }
}

function takePage(page) {
  if (Number(extras.subtitle.split(":")[1]) === page.number && !extras.bitmap) {
    addCue({ time: page.time, until: page.time + 15, lines: teletextSubtitle(page) });
  }
  if (!teletextView.hidden && page.number === extras.page) renderTeletext();
}

function addCue(cue) {
  // After a jump back, the same subtitles arrive again.
  extras.cues = extras.cues.filter((other) => Math.abs(other.time - cue.time) > 0.01);
  extras.cues.push(cue);
  extras.cues.sort((a, b) => a.time - b.time);
  const old = ui.video.currentTime - 120;
  while (extras.cues.length > 1 && extras.cues[0].until < old) extras.cues.shift();
}

function showSubtitles() {
  const now = ui.video.currentTime;
  const cue = extras.cues.findLast((other) => other.time <= now + 0.05);
  const visible = cue && cue.until > now ? cue : null;
  if (visible === extras.shown) return;
  extras.shown = visible;
  subtitleBox.replaceChildren();
  if (visible?.lines) {
    for (const parts of visible.lines) {
      const line = document.createElement("p");
      const text = document.createElement("span");
      for (const part of parts) {
        const piece = document.createElement("span");
        piece.textContent = part.text;
        piece.style.color = part.colour;
        text.append(piece);
      }
      line.append(text);
      subtitleBox.append(line);
    }
  }
  if (visible?.picture?.pictures.length) {
    const { size, pictures } = visible.picture;
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = size;
    const context = canvas.getContext("2d");
    for (const part of pictures) {
      if (part.width && part.height) context.putImageData(new ImageData(part.rgba, part.width, part.height), part.x, part.y);
    }
    subtitleBox.append(canvas);
  }
}
setInterval(showSubtitles, 80);

function showTeletext(visible) {
  teletextView.hidden = !visible;
  el("teletext-controls").hidden = !visible;
  if (visible) openPage(extras.page);
}

function openPage(number) {
  extras.page = number;
  extras.subpage = 0;
  pageInput.value = number;
  renderTeletext();
}

function renderTeletext() {
  const pages = extras.teletext.pages.get(extras.page);
  if (!pages) {
    teletextView.width = 600;
    teletextView.height = 600;
    const context = teletextView.getContext("2d");
    context.fillStyle = "#fff";
    context.font = "20px monospace";
    context.textAlign = "center";
    context.fillText(`Seite ${extras.page} wird gesucht …`, 300, 300);
    el("teletext-sub").hidden = true;
    return;
  }
  const numbers = [...pages.keys()].sort((a, b) => a - b);
  // Without a choice, show the page that came last.
  const number = pages.has(extras.subpage) ? extras.subpage : [...pages.keys()].at(-1);
  drawTeletext(teletextView, pages.get(number));
  el("teletext-sub").hidden = numbers.length < 2;
  el("teletext-sub").textContent = `${numbers.indexOf(number) + 1}/${numbers.length}`;
  extras.shownSubpage = number;
}

function neighbourPage(step) {
  const numbers = [...extras.teletext.pages.keys()].filter((number) => number < 900).sort((a, b) => a - b);
  const next = step > 0 ? numbers.find((number) => number > extras.page) : numbers.findLast((number) => number < extras.page);
  openPage(next ?? (step > 0 ? numbers[0] : numbers.at(-1)) ?? 100);
}

el("teletext-toggle").addEventListener("click", () => showTeletext(teletextView.hidden));
el("teletext-back").addEventListener("click", () => neighbourPage(-1));
el("teletext-next").addEventListener("click", () => neighbourPage(1));
el("teletext-sub").addEventListener("click", () => {
  const numbers = [...extras.teletext.pages.get(extras.page).keys()].sort((a, b) => a - b);
  extras.subpage = numbers[(numbers.indexOf(extras.shownSubpage) + 1) % numbers.length];
  renderTeletext();
});
/** While teletext is open, digits select a page instead of a channel. */
function enterPageDigit(digit) {
  if (teletextView.hidden) return false;
  const typed = (pageInput.value.length < 3 ? pageInput.value : "") + digit;
  pageInput.value = typed;
  if (/^[1-8]\d\d$/.test(typed)) openPage(Number(typed));
  return true;
}
pageInput.addEventListener("input", () => {
  if (/^[1-8]\d\d$/.test(pageInput.value)) openPage(Number(pageInput.value));
});
// A page number in the text works as a link.
teletextView.addEventListener("click", (event) => {
  const page = extras.teletext.pages.get(extras.page)?.get(extras.shownSubpage);
  if (!page) return;
  const area = teletextView.getBoundingClientRect();
  const column = Math.floor(((event.clientX - area.left) / area.width) * 40);
  const row = Math.floor(((event.clientY - area.top) / area.height) * 25);
  const text = (teletextRow(page, row) || []).map((cell) => cell.sign || " ").join("");
  const found = [...text.matchAll(/(?<!\d)[1-8]\d\d(?!\d)/g)].find(
    (match) => column >= match.index - 1 && column <= match.index + 3,
  );
  if (found) openPage(Number(found[0]));
  else if (row === 24 && page.links[Math.floor(column / 10)]) openPage(page.links[Math.floor(column / 10)]);
});

audioSelect.addEventListener("change", () => {
  extras.audio = Number(audioSelect.value);
  localStorage.setItem(`audio:${extras.channel}`, extras.audio);
  if (state.player?.reload) state.player.reload();
  else if (state.current) void startPlayback(state.current);
});
subtitleSelect.addEventListener("change", () => {
  localStorage.setItem("subtitles", subtitleSelect.value ? "on" : "off");
  chooseSubtitle();
});
