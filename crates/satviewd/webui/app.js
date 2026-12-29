const state = {
  services: [],
  filter: "tv",
  search: "",
  status: null,
};

const elements = {
  list: document.getElementById("service-list"),
  count: document.getElementById("service-count"),
  search: document.getElementById("search"),
  message: document.getElementById("message"),
  meter: document.getElementById("signal-meter"),
  platform: document.getElementById("status-platform"),
  adapter: document.getElementById("status-adapter"),
  lock: document.getElementById("status-lock"),
  signal: document.getElementById("status-signal"),
  cam: document.getElementById("status-cam"),
  player: document.getElementById("status-player"),
  tabs: document.getElementById("tabs"),
  scanStored: document.getElementById("scan-stored"),
  scanConfig: document.getElementById("scan-config"),
};

function setMessage(text, kind = "info") {
  elements.message.textContent = text;
  elements.message.dataset.kind = kind;
}

function formatTransponder(service) {
  const frequency = (service.frequency_hz / 1000000).toFixed(3).replace(".", ",");
  return `${frequency} MHz ${service.polarization}`;
}

function visibleServices() {
  const needle = state.search.trim().toLowerCase();
  return state.services.filter((service) => {
    const matchesFilter =
      state.filter === "all" ||
      (state.filter === "tv" && service.tv) ||
      (state.filter === "radio" && service.radio);
    if (!matchesFilter) return false;
    if (!needle) return true;
    return (
      service.name.toLowerCase().includes(needle) ||
      (service.provider || "").toLowerCase().includes(needle)
    );
  });
}

function render() {
  const services = visibleServices();
  elements.count.textContent = String(services.length);
  elements.list.innerHTML = "";
  if (services.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = "Keine Sender vorhanden. Starte einen Sendersuchlauf.";
    elements.list.appendChild(empty);
    return;
  }
  for (const service of services) {
    const row = document.createElement("div");
    row.className = "row";
    row.dataset.id = service.id;

    const lcn = document.createElement("span");
    lcn.className = "lcn";
    lcn.textContent = service.lcn === null || service.lcn === undefined ? "–" : String(service.lcn);

    const name = document.createElement("span");
    name.className = "name";
    name.textContent = service.name;

    const provider = document.createElement("span");
    provider.className = "provider";
    provider.textContent = service.provider || "";

    const transponder = document.createElement("span");
    transponder.className = "transponder";
    transponder.textContent = formatTransponder(service);

    const badges = document.createElement("span");
    badges.className = "badges";
    if (service.scrambled) {
      const badge = document.createElement("span");
      badge.className = "badge cam";
      badge.textContent = "CAM";
      badge.title = `Verschlüsselt (CA-System ${(service.ca_system_ids || [])
        .map((id) => "0x" + id.toString(16).toUpperCase())
        .join(", ")})`;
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
    play.textContent = "Wiedergabe";
    play.addEventListener("click", () => playService(service.id));

    row.append(lcn, name, provider, transponder, badges, play);
    elements.list.appendChild(row);
  }
}

async function loadServices() {
  try {
    const response = await fetch("/api/services");
    const payload = await response.json();
    state.services = payload.services || [];
    render();
  } catch (error) {
    setMessage(`Senderliste konnte nicht geladen werden: ${error}`, "error");
  }
}

async function loadStatus() {
  try {
    const response = await fetch("/api/status");
    const payload = await response.json();
    state.status = payload;
    elements.platform.textContent = payload.platform || "–";
    const adapter = (payload.adapters || [])[0];
    elements.adapter.textContent = adapter
      ? `${adapter.name} (${adapter.frontend_count} Frontend)`
      : "kein Adapter gefunden";
    if (payload.lock) {
      elements.lock.textContent = payload.lock.lock ? "vorhanden" : "kein Lock";
      const snr = payload.lock.snr;
      const strength = payload.lock.signal_strength;
      elements.signal.textContent =
        snr !== null && snr !== undefined
          ? `${snr.toFixed(1)} dB SNR`
          : strength !== null && strength !== undefined
            ? `${strength.toFixed(0)} %`
            : "–";
      elements.meter.style.width = `${Math.max(0, Math.min(100, strength || 0))}%`;
    } else {
      elements.lock.textContent = "–";
      elements.signal.textContent = "–";
      elements.meter.style.width = "0%";
    }
    const cam = (payload.cam || [])[0];
    elements.cam.textContent = cam
      ? cam.module_ready
        ? "bereit"
        : cam.module_present
          ? "gesteckt, nicht bereit"
          : "kein Modul"
      : "kein CI-Slot";
    elements.player.textContent = payload.player || "nicht gefunden";
  } catch (error) {
    setMessage(`Status konnte nicht geladen werden: ${error}`, "error");
  }
}

async function playService(id) {
  setMessage("Starte Wiedergabe …");
  try {
    const response = await fetch(`/api/play?id=${id}`);
    const payload = await response.json();
    if (payload.ok) {
      setMessage(`Wiedergabe läuft in ${payload.player} (${payload.url})`, "ok");
    } else {
      setMessage(`${payload.error}${payload.url ? ` – Stream: ${payload.url}` : ""}`, "error");
    }
  } catch (error) {
    setMessage(`Wiedergabe fehlgeschlagen: ${error}`, "error");
  }
}

async function scan(mode) {
  setMessage("Sendersuchlauf läuft, das kann einige Minuten dauern …");
  elements.scanStored.disabled = true;
  elements.scanConfig.disabled = true;
  try {
    const response = await fetch(`/api/scan?mode=${mode}`);
    const payload = await response.json();
    const report = payload.report || {};
    const errors = (report.errors || []).length;
    setMessage(
      `Suchlauf: ${report.locked_transponders}/${report.scanned_transponders} Transponder, ` +
        `${report.discovered_services} Sender, neu ${report.merge?.added || 0}` +
        (errors ? `, ${errors} Fehler` : ""),
      errors ? "warn" : "ok",
    );
    await loadServices();
    await loadStatus();
  } catch (error) {
    setMessage(`Suchlauf fehlgeschlagen: ${error}`, "error");
  } finally {
    elements.scanStored.disabled = false;
    elements.scanConfig.disabled = false;
  }
}

elements.tabs.addEventListener("click", (event) => {
  const target = event.target.closest(".tab");
  if (!target) return;
  state.filter = target.dataset.filter;
  for (const tab of elements.tabs.querySelectorAll(".tab")) {
    tab.classList.toggle("active", tab === target);
  }
  render();
});

elements.search.addEventListener("input", () => {
  state.search = elements.search.value;
  render();
});

elements.scanStored.addEventListener("click", () => scan("stored"));
elements.scanConfig.addEventListener("click", () => scan("config"));

loadServices();
loadStatus();
setInterval(loadStatus, 5000);
