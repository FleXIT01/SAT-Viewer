// Programme table and timer dialog. Loaded before app.js, which owns `state`.

const GUIDE_PIXELS_PER_MINUTE = 5;
const DAY_SECONDS = 86400;

const guide = { day: 0, request: 0 };

function dayStart(offset) {
  const date = new Date();
  date.setHours(0, 0, 0, 0);
  // Setting the day keeps local midnight correct when the clocks change.
  date.setDate(date.getDate() + offset);
  return Math.floor(date.getTime() / 1000);
}

function clock(unix) {
  return new Date(unix * 1000).toLocaleTimeString("de-AT", { hour: "2-digit", minute: "2-digit" });
}

function unixNow() {
  return Math.floor(Date.now() / 1000);
}

async function loadGuideWindow(from, until) {
  const payload = await getJson(`/api/guide?from=${from}&until=${until}`);
  return new Map(payload.services.map((entry) => [entry.id, entry.events]));
}

function currentEvent(events, now = unixNow()) {
  return (events || []).find(
    (event) => event.start_unix <= now && event.start_unix + event.duration_seconds > now,
  );
}

// Keeps "what is on now" for the channel list.
async function loadNow() {
  try {
    const now = unixNow();
    state.now = await loadGuideWindow(now, now + 1);
    renderServices();
  } catch (error) {
    /* Die Liste funktioniert auch ohne Programmdaten */
  }
}

function renderGuideDays() {
  const days = el("guide-days");
  days.innerHTML = "";
  for (let offset = 0; offset < 8; offset += 1) {
    const button = document.createElement("button");
    button.className = `tab${offset === guide.day ? " active" : ""}`;
    button.textContent =
      offset === 0
        ? "Heute"
        : offset === 1
          ? "Morgen"
          : new Date(dayStart(offset) * 1000).toLocaleDateString("de-AT", {
              weekday: "short",
              day: "2-digit",
              month: "2-digit",
            });
    button.addEventListener("click", () => {
      guide.day = offset;
      void loadGuide(offset === 0 ? "now" : "evening");
    });
    days.appendChild(button);
  }
}

function scrollGuideTo(target) {
  const from = dayStart(guide.day);
  const unix = target === "now" ? unixNow() - 1800 : from + (20 * 60 + 15) * 60;
  el("guide-grid").scrollLeft = Math.max(0, ((unix - from) / 60) * GUIDE_PIXELS_PER_MINUTE);
}

async function loadGuide(scrollTarget) {
  const request = (guide.request += 1);
  renderGuideDays();
  const from = dayStart(guide.day);
  const until = dayStart(guide.day + 1);
  try {
    const [events] = await Promise.all([loadGuideWindow(from, until), loadTimers()]);
    if (request !== guide.request) return;
    guide.events = events;
    renderGuide();
    if (scrollTarget) scrollGuideTo(scrollTarget);
  } catch (error) {
    el("guide-hint").textContent = `Programm nicht ladbar: ${error.message || error}`;
  }
}

function renderGuideStatus() {
  const epg = state.status?.epg;
  if (!epg || Date.now() < (guide.noticeUntil || 0)) return;
  const hint = el("guide-hint");
  if (epg.running) {
    hint.textContent = `Programmdaten werden empfangen, noch ${epg.pending} Frequenzen …`;
  } else if (epg.pending) {
    hint.textContent = `Für ${epg.pending} Frequenzen fehlen aktuelle Daten. Sie werden geladen, sobald eine Minute lang niemand schaut.`;
  } else {
    hint.textContent = "Alle Programmdaten sind aktuell.";
  }
}

function timerFor(service, event) {
  return (state.timers || []).find(
    (timer) =>
      timer.service_id === service.id &&
      (timer.status === "planned" || timer.status === "running") &&
      timer.start_unix <= event.start_unix &&
      timer.start_unix + timer.duration_seconds >= event.start_unix + event.duration_seconds,
  );
}

function renderGuide() {
  const grid = el("guide-grid");
  const { scrollLeft, scrollTop } = grid;
  const from = dayStart(guide.day);
  const minutes = (dayStart(guide.day + 1) - from) / 60;
  const width = `${minutes * GUIDE_PIXELS_PER_MINUTE}px`;
  const now = unixNow();
  const services = visibleServices().filter((service) => guide.events?.has(service.id));
  grid.innerHTML = "";

  const head = document.createElement("div");
  head.className = "guide-row guide-head";
  const corner = document.createElement("div");
  corner.className = "guide-channel";
  corner.textContent = `${services.length} Sender`;
  const scale = document.createElement("div");
  scale.className = "guide-track";
  scale.style.width = width;
  for (let minute = 0; minute < minutes; minute += 30) {
    const mark = document.createElement("span");
    mark.className = "guide-mark";
    mark.style.left = `${minute * GUIDE_PIXELS_PER_MINUTE}px`;
    mark.textContent = clock(from + minute * 60);
    scale.appendChild(mark);
  }
  head.append(corner, scale);
  grid.appendChild(head);

  for (const service of services) {
    const row = document.createElement("div");
    row.className = "guide-row";
    const channel = document.createElement("button");
    channel.className = "guide-channel";
    channel.textContent = service.name;
    channel.title = `${service.name} einschalten`;
    channel.addEventListener("click", () => {
      showView("live");
      void startPlayback(service);
    });
    const track = document.createElement("div");
    track.className = "guide-track";
    track.style.width = width;
    for (const event of guide.events.get(service.id)) {
      const start = Math.max(0, (event.start_unix - from) / 60);
      const end = Math.min(minutes, (event.start_unix + event.duration_seconds - from) / 60);
      const block = document.createElement("button");
      block.className = "guide-event";
      if (event.start_unix + event.duration_seconds <= now) block.classList.add("past");
      else if (event.start_unix <= now) block.classList.add("current");
      if (timerFor(service, event)) block.classList.add("timer");
      block.style.left = `${start * GUIDE_PIXELS_PER_MINUTE}px`;
      block.style.width = `${Math.max(2, (end - start) * GUIDE_PIXELS_PER_MINUTE - 2)}px`;
      const title = document.createElement("span");
      title.textContent = event.name || "(ohne Titel)";
      const time = document.createElement("small");
      time.textContent = clock(event.start_unix);
      block.append(title, time);
      block.title = `${clock(event.start_unix)} ${event.name}`;
      block.addEventListener("click", () => openEvent(service, event));
      track.appendChild(block);
    }
    if (guide.day === 0) {
      const line = document.createElement("span");
      line.className = "guide-now";
      line.style.left = `${((now - from) / 60) * GUIDE_PIXELS_PER_MINUTE}px`;
      track.appendChild(line);
    }
    row.append(channel, track);
    grid.appendChild(row);
  }
  if (!services.length) {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = "Für diese Auswahl gibt es noch keine Programmdaten. „Alles laden“ holt sie vom Satelliten.";
    grid.appendChild(empty);
  }
  grid.scrollLeft = scrollLeft;
  grid.scrollTop = scrollTop;
  renderGuideStatus();
}

async function refreshGuide() {
  try {
    await getJson("/api/epg/refresh", { method: "POST" });
    el("guide-hint").textContent = state.player
      ? "Die Daten werden geladen, sobald du die Wiedergabe beendest."
      : "Programmdaten werden geladen …";
  } catch (error) {
    el("guide-hint").textContent = `Laden fehlgeschlagen: ${error.message || error}`;
  }
}

function openEvent(service, event) {
  const now = unixNow();
  const end = event.start_unix + event.duration_seconds;
  el("event-title").textContent = event.name || "(ohne Titel)";
  el("event-time").textContent =
    `${service.name} · ${formatTime(event.start_unix)} – ${clock(end)} · ${formatDuration(event.duration_seconds)}`;
  el("event-text").textContent = event.text || "Keine Beschreibung vorhanden.";
  const watch = el("event-watch");
  watch.hidden = event.start_unix > now || end <= now;
  watch.onclick = () => {
    el("event-dialog").close();
    showView("live");
    void startPlayback(service);
  };
  const timer = timerFor(service, event);
  const record = el("event-record");
  record.hidden = end <= now;
  record.textContent = timer ? "Aufnahme löschen" : "Aufnahme programmieren";
  record.onclick = async () => {
    el("event-dialog").close();
    if (timer) await deleteTimer(timer);
    else openTimerDialog(service, event);
  };
  const series = (state.series || []).some(
    (entry) => entry.service_id === service.id && belongsToSeries(event.name, entry.title),
  );
  const seriesButton = el("event-series");
  seriesButton.hidden = !event.name || series;
  seriesButton.onclick = () => {
    el("event-dialog").close();
    openSeriesDialog(service, event);
  };
  const remind = el("event-remind");
  remind.hidden = event.start_unix <= now;
  remind.textContent = reminderFor(service, event) ? "Nicht mehr erinnern" : "Erinnern";
  remind.onclick = () => {
    el("event-dialog").close();
    void toggleReminder(service, event);
  };
  el("event-dialog").showModal();
}

// Same rule as in timers.rs.
function belongsToSeries(title, series) {
  const name = title.trim().toLowerCase();
  const start = series.trim().toLowerCase();
  return name.startsWith(start) && !/^[\p{L}\p{N}]/u.test(name.slice(start.length));
}

// Many channels append the title or number of the episode.
function seriesTitle(name) {
  return name.split(/: | [-–] |\s*\([\d/]+\)/)[0].trim() || name;
}

/** Without a channel, the title is a search on all channels. */
function openSeriesDialog(service, event, search) {
  const form = el("series-form");
  el("series-heading").textContent = service ? "Alle Folgen aufnehmen" : "Suchauftrag";
  el("series-label").textContent = service ? "Titel beginnt mit" : "Titel enthält";
  el("series-text").textContent = service
    ? `SAT-Viewer nimmt jede passende Sendung auf ${service.name} auf, sobald sie im TV-Programm steht.`
    : "SAT-Viewer nimmt jede passende Sendung auf allen sichtbaren Sendern auf, sobald sie im TV-Programm steht.";
  form.title.value = service ? seriesTitle(event.name) : search;
  form.before.value = localStorage.getItem("timer-before") ?? 5;
  form.after.value = localStorage.getItem("timer-after") ?? 10;
  el("series-error").textContent = "";
  form.onsubmit = (submit) => {
    submit.preventDefault();
    void saveSeries(service, form);
  };
  el("series-dialog").showModal();
}

async function saveSeries(service, form) {
  const params = new URLSearchParams({
    id: service ? service.id : 0,
    title: form.title.value,
    before: String(Number(form.before.value) * 60),
    after: String(Number(form.after.value) * 60),
    skip_repeats: form.skip_repeats.checked ? "1" : "0",
  });
  try {
    const payload = await getJson(`/api/series?${params}`, { method: "POST" });
    el("series-dialog").close();
    await loadTimers();
    const dates = payload.planned === 1 ? "1 Aufnahme" : `${payload.planned} Aufnahmen`;
    const conflicts = state.timers.filter(
      (timer) => timer.series === payload.series_id && timer.conflicts.length,
    ).length;
    notice(
      `${service ? "Serie" : "Suchauftrag"} gespeichert: ${form.title.value}. ${dates} geplant.` +
        (conflicts ? ` ${conflicts} davon überschneiden sich mit anderen, siehe „Timer“.` : ""),
      conflicts ? "warn" : "ok",
    );
    if (state.view === "guide") renderGuide();
  } catch (error) {
    el("series-error").textContent = `Nicht gespeichert: ${error.message || error}`;
  }
}

async function deleteSeries(series) {
  if (!window.confirm(`${series.service_id ? "Serie" : "Suchauftrag"} „${series.title}“ und ihre geplanten Aufnahmen löschen? Fertige Aufnahmen bleiben.`)) return;
  try {
    await getJson(`/api/series/delete?series=${series.id}`, { method: "POST" });
    await loadTimers();
    if (state.view === "guide") renderGuide();
  } catch (error) {
    notice(`Löschen fehlgeschlagen: ${error.message || error}`, "error");
  }
}

// Shows a message in the view that the user is looking at.
function notice(text, kind) {
  message(text, kind);
  if (state.view === "guide") {
    el("guide-hint").textContent = text;
    guide.noticeUntil = Date.now() + 15000;
  }
}

async function searchGuide() {
  const query = el("guide-search").value.trim();
  const results = el("guide-results");
  const request = (guide.search = (guide.search || 0) + 1);
  const active = query.length >= 2;
  results.hidden = !active;
  el("guide-grid").hidden = active;
  if (!active) return;
  try {
    const payload = await getJson(`/api/search?q=${encodeURIComponent(query)}`);
    if (request !== guide.search) return;
    const services = new Map(state.services.map((service) => [service.id, service]));
    results.innerHTML = "";
    if (query.length >= 3) {
      const order = document.createElement("button");
      order.className = "button small search-order";
      order.textContent = `Alles mit „${query}“ aufnehmen, auch künftig`;
      order.addEventListener("click", () => openSeriesDialog(null, null, query));
      results.append(order);
    }
    const before = results.childElementCount;
    for (const { id, event } of payload.results) {
      const service = services.get(id);
      if (!service) continue;
      const row = document.createElement("button");
      row.className = "row search-row";
      const time = document.createElement("span");
      time.className = "epg-time";
      time.textContent = formatTime(event.start_unix);
      const channel = document.createElement("span");
      channel.className = "search-channel";
      channel.textContent = service.name;
      const title = document.createElement("span");
      title.className = "epg-name";
      title.textContent = `${timerFor(service, event) ? "● " : ""}${event.name || "(ohne Titel)"}`;
      row.append(time, channel, title);
      row.addEventListener("click", () => openEvent(service, event));
      results.appendChild(row);
    }
    if (results.childElementCount === before) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.textContent = "Keine kommende Sendung gefunden.";
      results.appendChild(empty);
    }
  } catch (error) {
    results.textContent = `Suche fehlgeschlagen: ${error.message || error}`;
  }
}

function localDate(unix) {
  const date = new Date(unix * 1000);
  const two = (value) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
}

function openTimerDialog(service, event) {
  const form = el("timer-form");
  form.service.innerHTML = "";
  for (const item of state.services.filter((entry) => !entry.hidden || entry.id === service?.id)) {
    form.service.add(new Option(item.name, item.id));
  }
  const chosen = service || state.current;
  if (chosen) form.service.value = chosen.id;
  const now = unixNow();
  const start = event ? event.start_unix : now - (now % 300) + 300;
  const end = event ? start + event.duration_seconds : start + 3600;
  form.title.value = event?.name || "";
  form.date.value = localDate(start);
  form.start.value = clock(start);
  form.end.value = clock(end);
  form.repeat.value = "once";
  form.before.value = event ? (localStorage.getItem("timer-before") ?? 5) : 0;
  form.after.value = event ? (localStorage.getItem("timer-after") ?? 10) : 0;
  // Programme data has exact times that the minute fields would lose.
  form.dataset.event = event ? JSON.stringify([start, end]) : "";
  el("timer-error").textContent = "";
  el("timer-dialog").showModal();
}

async function saveTimer(submit) {
  submit.preventDefault();
  const form = el("timer-form");
  const before = Number(form.before.value) * 60;
  const after = Number(form.after.value) * 60;
  let start = new Date(`${form.date.value}T${form.start.value}`).getTime() / 1000;
  let end = new Date(`${form.date.value}T${form.end.value}`).getTime() / 1000;
  // Ends after midnight.
  if (end <= start) end = new Date(end * 1000).setDate(new Date(end * 1000).getDate() + 1) / 1000;
  if (form.dataset.event) {
    const [eventStart, eventEnd] = JSON.parse(form.dataset.event);
    if (Math.abs(eventStart - start) < 60 && Math.abs(eventEnd - end) < 60) {
      [start, end] = [eventStart, eventEnd];
    }
    localStorage.setItem("timer-before", form.before.value);
    localStorage.setItem("timer-after", form.after.value);
  }
  start -= before;
  end += after;
  const params = new URLSearchParams({
    id: form.service.value,
    start: String(start),
    duration: String(end - start),
    title: form.title.value,
    repeat: form.repeat.value,
  });
  try {
    const response = await fetch(`/api/timers?${params}`, { method: "POST" });
    const payload = await response.json();
    if (!payload.ok) throw new Error(payload.error);
    el("timer-dialog").close();
    const name = form.title.value || form.service.selectedOptions[0].text;
    if (payload.conflicts.length) {
      notice(`„${name}“ überschneidet sich mit: ${payload.conflicts.join(", ")}. Die Box kann nur eine Sendung auf einmal aufnehmen.`, "warn");
    } else {
      notice(`Aufnahme programmiert: ${name}, ${formatTime(start)}`, "ok");
    }
    await loadTimers();
    if (state.view === "guide") renderGuide();
  } catch (error) {
    el("timer-error").textContent = `Nicht gespeichert: ${error.message || error}`;
  }
}

async function deleteTimer(timer) {
  if (timer.status === "running" && !window.confirm("Diese Aufnahme läuft gerade. Jetzt beenden?")) return;
  if (timer.status === "planned" && timer.repeat !== "once" && !window.confirm(`Alle Wiederholungen von „${timer.name}“ löschen?`)) return;
  try {
    await getJson(`/api/timers/delete?timer=${timer.id}`, { method: "POST" });
    await loadTimers();
    if (state.view === "guide") renderGuide();
  } catch (error) {
    notice(`Löschen fehlgeschlagen: ${error.message || error}`, "error");
  }
}
