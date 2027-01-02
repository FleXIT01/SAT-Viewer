// Channel management. Loaded before app.js, which owns `state`.

// Order that viewers in Austria expect. HD variants come first within a line.
const USUAL_ORDER = [
  /^orf ?1/i,
  /^orf ?2(?! ?europe)/i,
  /^orf ?(iii|3)/i,
  /^orf ?sport/i,
  /^orf/i,
  /^atv(?!2| ?2)/i,
  /^puls ?4/i,
  /^servustv/i,
  /^atv ?2/i,
  /^puls ?24/i,
  /^oe24/i,
  /^das erste/i,
  /^zdf(?!_|neo|info| ?neo| ?info)/i,
  /^rtl(?! ?zwei|up|2| ?radio|television .*bayern)/i,
  /^sat\.1(?! ?gold)/i,
  /^prosieben(?! ?maxx)/i,
  /^vox(?!up)/i,
  /^kabel ?eins(?! ?doku)/i,
  /^rtl ?(zwei|2)/i,
  /^3sat/i,
  /^arte/i,
  /^zdf_?neo/i,
  /^zdf ?info/i,
  /^nitro/i,
  /^sixx/i,
  /^sat\.1 ?gold/i,
  /^pro(sieben|7) ?maxx/i,
  /^kabel ?eins ?doku/i,
  /^tele ?5/i,
  /^dmax/i,
  /^br fernsehen/i,
];

function usualRank(service) {
  const index = USUAL_ORDER.findIndex((pattern) => pattern.test(service.name));
  const group = index < 0 ? USUAL_ORDER.length : index;
  const hd = / hd/i.test(service.name) ? 0 : 1;
  return [group, hd];
}

function byName(a, b) {
  return a.name.localeCompare(b.name, "de", { numeric: true, sensitivity: "base" });
}

function byUsualOrder(a, b) {
  const [rankA, hdA] = usualRank(a);
  const [rankB, hdB] = usualRank(b);
  return rankA - rankB || hdA - hdB || byName(a, b);
}

async function updateServices(change) {
  try {
    await getJson("/api/services/update", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(change),
    });
    await loadServices();
    return true;
  } catch (error) {
    channelMessage(`Änderung fehlgeschlagen: ${error.message || error}`);
    return false;
  }
}

const selection = { ids: new Set(), last: null };

function selectedServices() {
  return managedServices().filter((service) => selection.ids.has(service.id));
}

function showSelection() {
  const shown = managedServices().length;
  const count = selectedServices().length;
  el("selection-actions").hidden = !count;
  el("selection-count").textContent = count ? `${count} ausgewählt` : "";
  el("select-all").checked = count > 0 && count === shown;
  el("select-all").indeterminate = count > 0 && count < shown;
}

// Shift selects everything up to the last clicked service.
function selectService(index, checked, range) {
  const services = managedServices();
  const last = services.findIndex((service) => service.id === selection.last);
  const [from, to] = range && last >= 0 ? [Math.min(last, index), Math.max(last, index)] : [index, index];
  for (const service of services.slice(from, to + 1)) {
    if (checked) selection.ids.add(service.id);
    else selection.ids.delete(service.id);
  }
  selection.last = services[index].id;
  if (from !== to) renderChannels();
  else showSelection();
}

async function changeSelection(change) {
  const ids = selectedServices().map((service) => service.id);
  if (!(await updateServices({ ids, ...change }))) return;
  selection.ids.clear();
  renderChannels();
}

function moveSelection() {
  const services = managedServices();
  const chosen = selectedServices();
  const answer = window.prompt(`Auf welchen Platz sollen die ${chosen.length} Sender? (1 bis ${services.length})`, "1");
  const place = Number.parseInt(answer ?? "", 10);
  if (!Number.isFinite(place)) return;
  const rest = services.filter((service) => !selection.ids.has(service.id));
  rest.splice(Math.max(0, place - 1), 0, ...chosen);
  selection.ids.clear();
  void saveOrder(rest);
}

function showScan(scan) {
  const running = Boolean(scan?.running);
  const progress = el("scan-progress");
  progress.hidden = !running;
  el("scan-stop").hidden = !running;
  ui.scanStored.disabled = running;
  ui.scanConfig.disabled = running;
  if (running) {
    state.scanning = true;
    if (scan.total) {
      progress.max = scan.total;
      progress.value = scan.done;
      channelMessage(`Suchlauf: Frequenz ${scan.done + 1} von ${scan.total}, ${scan.services} Sender empfangen, ${scan.added} neu.`);
    } else {
      progress.removeAttribute("value");
      channelMessage("Suchlauf startet …");
    }
  } else if (state.scanning) {
    state.scanning = false;
    const report = scan?.report;
    if (scan?.error || !report) {
      channelMessage(`Suchlauf fehlgeschlagen: ${scan?.error || "SAT-Viewer wurde neu gestartet"}`);
    } else {
      const missing = report.scanned_transponders - report.locked_transponders;
      const stopped = (report.errors || []).some((error) => error.startsWith("Suchlauf vorzeitig"));
      channelMessage(
        `Suchlauf ${stopped ? "abgebrochen" : "fertig"}: ${report.discovered_services} Sender empfangen, ${report.merge?.added || 0} neu` +
          (missing ? `, ${missing} Frequenzen ohne Empfang.` : "."),
      );
    }
    void loadServices();
  }
}

function channelMessage(text) {
  el("channel-hint").textContent = text;
}

function managedServices() {
  return visibleServices(el("show-hidden").checked);
}

// Puts the shown services in a new order. Services outside the filter keep their places.
function saveOrder(reordered) {
  const shown = new Set(reordered.map((service) => service.id));
  const next = reordered[Symbol.iterator]();
  const order = state.services.map((service) =>
    shown.has(service.id) ? next.next().value.id : service.id,
  );
  return updateServices({ order });
}

function moveService(from, to) {
  const services = managedServices();
  const target = Math.max(0, Math.min(services.length - 1, to));
  if (from === target) return;
  const [moved] = services.splice(from, 1);
  services.splice(target, 0, moved);
  void saveOrder(services);
}

async function sortServices(compare, label) {
  const sorted = state.services.some((service) => service.position);
  if (sorted && !window.confirm("Deine bisherige Reihenfolge wird ersetzt. Fortfahren?")) return;
  if (await saveOrder(managedServices().sort(compare))) channelMessage(label);
}

// Reason why a service cannot be watched with this box, or null.
function unusableReason(service, camIds) {
  if (!service.playable) return "ohne Bild und Ton";
  if (!service.tv && !service.radio) return "Datendienste";
  if (
    camIds.length &&
    service.scrambled &&
    service.ca_system_ids.length &&
    !service.ca_system_ids.some((id) => camIds.includes(id))
  ) {
    return "mit deiner Karte nicht zu entschlüsseln";
  }
  return null;
}

async function hideUnusable() {
  const camIds = (state.status?.cam || []).flatMap((slot) => slot.ca_system_ids);
  const reasons = {};
  const ids = [];
  for (const service of state.services) {
    if (service.hidden || service.favorite) continue;
    const reason = unusableReason(service, camIds);
    if (!reason) continue;
    reasons[reason] = (reasons[reason] || 0) + 1;
    ids.push(service.id);
  }
  const camHint = camIds.length
    ? ""
    : " Das CI-Modul ist noch nicht gelesen. Schalte einmal ORF ein, dann lassen sich auch fremde Pay-TV-Sender ausblenden.";
  if (!ids.length) {
    channelMessage(`Nichts auszublenden.${camHint}`);
    return;
  }
  const summary = Object.entries(reasons).map(([reason, count]) => `${count} ${reason}`);
  if (!window.confirm(`${ids.length} Einträge ausblenden?\n\n${summary.join("\n")}\n\nDu kannst sie jederzeit wieder einblenden.`)) return;
  if (await updateServices({ ids, hidden: true })) {
    channelMessage(`${ids.length} Einträge ausgeblendet.${camHint}`);
  }
}

function renameService(service) {
  const name = window.prompt(
    `Neuer Name für „${service.received_name || service.name}“. Leer lassen stellt den Originalnamen her.`,
    service.name,
  );
  if (name !== null) void updateServices({ ids: [service.id], name });
}

function channelButton(text, title, action) {
  const button = document.createElement("button");
  button.className = "button ghost small";
  button.textContent = text;
  button.title = title;
  button.setAttribute("aria-label", title);
  button.addEventListener("click", action);
  return button;
}

function renderChannels() {
  const list = el("channel-list");
  const services = managedServices();
  list.innerHTML = "";
  el("channel-count").textContent = String(services.length);
  services.forEach((service, index) => {
    const row = document.createElement("div");
    row.className = `channel-row${service.hidden ? " is-hidden" : ""}`;
    row.draggable = true;
    row.addEventListener("dragstart", (event) => {
      event.dataTransfer.setData("text/plain", String(index));
      event.dataTransfer.effectAllowed = "move";
    });
    row.addEventListener("dragover", (event) => {
      event.preventDefault();
      row.classList.add("drop");
    });
    row.addEventListener("dragleave", () => row.classList.remove("drop"));
    row.addEventListener("drop", (event) => {
      event.preventDefault();
      row.classList.remove("drop");
      const from = Number.parseInt(event.dataTransfer.getData("text/plain"), 10);
      if (from >= 0) moveService(from, index);
    });

    const select = document.createElement("input");
    select.type = "checkbox";
    select.checked = selection.ids.has(service.id);
    select.setAttribute("aria-label", `${service.name} auswählen`);
    select.addEventListener("click", (event) => selectService(index, select.checked, event.shiftKey));

    const place = document.createElement("input");
    place.type = "number";
    place.min = "1";
    place.value = String(index + 1);
    place.title = "Platz eintippen und Enter drücken";
    place.setAttribute("aria-label", `Platz von ${service.name}`);
    place.addEventListener("change", () => moveService(index, Number(place.value) - 1));

    const name = document.createElement("span");
    name.className = "name";
    name.textContent = service.name;
    const info = document.createElement("span");
    info.className = "channel-info";
    info.textContent = [
      service.provider,
      service.transponder,
      service.scrambled ? "verschlüsselt" : "",
    ]
      .filter(Boolean)
      .join(" · ");

    row.append(
      select,
      place,
      name,
      info,
      channelButton("↑", `${service.name} nach oben`, () => moveService(index, index - 1)),
      channelButton("↓", `${service.name} nach unten`, () => moveService(index, index + 1)),
      channelButton(service.favorite ? "★" : "☆", service.favorite ? "Aus Favoriten entfernen" : "Zu Favoriten", () =>
        updateServices({ ids: [service.id], favorite: !service.favorite }),
      ),
      channelButton("Umbenennen", `${service.name} umbenennen`, () => renameService(service)),
      channelButton(service.hidden ? "Einblenden" : "Ausblenden", `${service.name} ${service.hidden ? "einblenden" : "ausblenden"}`, () =>
        updateServices({ ids: [service.id], hidden: !service.hidden }),
      ),
    );
    list.appendChild(row);
  });
  if (!services.length) {
    list.innerHTML = '<div class="empty">Keine Sender in dieser Auswahl.</div>';
  }
  showSelection();
}
