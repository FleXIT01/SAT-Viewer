"use strict";

// Removes parts of a recording. The result is a new file, the original stays.

const cutting = { file: null, removed: [], from: null };

function openCutter(file) {
  if (state.player?.recording !== file.name) void playRecording(file);
  cutting.file = file;
  cutting.removed = [];
  cutting.from = null;
  el("cutter").hidden = false;
  renderCuts();
  message("Spule an die Stelle und wähle, was weg soll.", "ok");
}

function closeCutter() {
  cutting.file = null;
  el("cutter").hidden = true;
}

function renderCuts() {
  const list = el("cut-list");
  list.replaceChildren();
  cutting.removed.sort((a, b) => a[0] - b[0]);
  cutting.removed.forEach((range, index) => {
    const entry = document.createElement("button");
    entry.className = "button ghost small";
    entry.textContent = `${clockTime(range[0])} bis ${clockTime(range[1])} ✕`;
    entry.title = "Diesen Teil doch behalten";
    entry.addEventListener("click", () => {
      cutting.removed.splice(index, 1);
      renderCuts();
    });
    list.append(entry);
  });
  const waiting = cutting.from !== null;
  el("cut-advert").textContent = waiting ? `Werbung endet hier (ab ${clockTime(cutting.from)})` : "Werbung beginnt hier";
  el("cut-save").disabled = !cutting.removed.length || waiting;
}

function removePart(from, until) {
  if (until - from < 0.5) {
    message("Spule zuerst ein Stück weiter.", "warn");
    return;
  }
  cutting.removed.push([from, until]);
  renderCuts();
}

el("cut-before").addEventListener("click", () => removePart(0, ui.video.currentTime));
el("cut-after").addEventListener("click", () => {
  const end = cutting.file.duration_seconds || ui.video.duration;
  removePart(ui.video.currentTime, end);
});
el("cut-advert").addEventListener("click", () => {
  const now = ui.video.currentTime;
  if (cutting.from === null) {
    cutting.from = now;
    renderCuts();
    return;
  }
  const from = cutting.from;
  cutting.from = null;
  removePart(Math.min(from, now), Math.max(from, now));
  renderCuts();
});
el("cut-cancel").addEventListener("click", closeCutter);
el("cut-save").addEventListener("click", async () => {
  const { file, removed } = cutting;
  try {
    await getJson(`/api/recordings/cut?file=${encodeURIComponent(file.name)}`, {
      method: "POST",
      body: JSON.stringify(removed),
    });
    closeCutter();
    message("Die Aufnahme wird geschnitten. Das Original bleibt erhalten.", "ok");
    await loadRecordings();
  } catch (error) {
    message(`Nicht geschnitten: ${error.message || error}`, "error");
  }
});
