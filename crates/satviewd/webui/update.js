// Looks for a newer published version on GitHub and lets the start script load it.

const REPOSITORY = "FleXIT01/SAT-Viewer";
const UPDATE_CHECK_MS = 3600 * 1000;

// Number of changes that this version lacks, or null if it was never published.
async function missingChanges(commit) {
  const response = await fetch(
    `https://api.github.com/repos/${REPOSITORY}/compare/${commit}...main?per_page=1`,
  );
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`GitHub antwortet mit ${response.status}`);
  return (await response.json()).ahead_by;
}

function showUpdate(count) {
  const button = el("update");
  button.textContent = count ? "Update verfügbar" : "Nach Updates suchen";
  button.classList.toggle("ghost", !count);
}

// Tells after a restart whether the update worked.
function reportUpdate(commit) {
  const before = sessionStorage.getItem("updated-from");
  if (!before || !commit) return;
  sessionStorage.removeItem("updated-from");
  if (before === commit) {
    message("Das Update hat nicht geklappt. Es läuft weiter die bisherige Version.", "error");
  } else {
    message("Update fertig. SAT-Viewer ist auf dem neuesten Stand.", "ok");
  }
}

let lastCheck = 0;

async function checkQuietly(commit) {
  const last = Math.max(lastCheck, Number(localStorage.getItem("update-check") || 0));
  if (!commit || Date.now() - last < UPDATE_CHECK_MS) return;
  lastCheck = Date.now();
  try {
    const count = await missingChanges(commit);
    showUpdate(count);
    // Look again at the next visit as long as an update waits.
    if (!count) localStorage.setItem("update-check", String(Date.now()));
  } catch (error) {
    /* Ohne Internet bleibt alles, wie es ist. */
  }
}

async function update() {
  const { commit, can_update: canUpdate } = state.status || {};
  const button = el("update");
  button.disabled = true;
  try {
    message("Suche nach einer neuen Version …");
    const count = commit ? await missingChanges(commit) : null;
    showUpdate(count);
    if (count === null) {
      message("Diese Version stammt nicht von GitHub und lässt sich nicht vergleichen.", "warn");
      return;
    }
    if (count === 0) {
      message("SAT-Viewer ist aktuell.", "ok");
      return;
    }
    if (state.status.autostarted) {
      message("Neue Version verfügbar. Klicke im Anwendungsmenü mit rechts auf SAT-Viewer und wähle „Aktualisieren“.", "warn");
      return;
    }
    if (!canUpdate) {
      message(`Neue Version verfügbar: https://github.com/${REPOSITORY}`, "warn");
      return;
    }
    const question = [
      "Neue Version laden?",
      "SAT-Viewer startet neu und fragt dabei nach deinem Passwort. Meist dauert das etwa eine Minute.",
    ];
    if (state.recordings.length) question.push("ACHTUNG: Die laufende Aufnahme wird unterbrochen und geht danach in einer neuen Datei weiter.");
    if (!window.confirm(question.join("\n\n"))) return;
    stopPlayback();
    await getJson("/api/update", { method: "POST" });
    sessionStorage.setItem("updated-from", commit);
    await waitForRestart();
  } catch (error) {
    message(`Update fehlgeschlagen: ${error.message || error}`, "error");
  } finally {
    button.disabled = false;
  }
}

async function waitForRestart() {
  clearInterval(statusTimer);
  clearInterval(nowTimer);
  document.body.innerHTML = `
    <div class="updating" role="status">
      <h1>SAT-Viewer wird aktualisiert</h1>
      <progress></progress>
      <p><strong>Gleich fragt ein Fenster nach deinem Passwort.</strong>
        Hast du SAT-Viewer in einem Terminal gestartet, steht die Frage dort.</p>
      <p>Lass diese Seite offen, sie lädt danach von selbst neu. Bisher: <span id="update-time">0</span> s</p>
      <p id="update-help" hidden>Das dauert länger als üblich. Kam kein Passwortfenster oder hast du es
        geschlossen? Dann klicke im Anwendungsmenü auf SAT-Viewer. Muss auch der Treiber neu gebaut werden,
        kann es einige Minuten dauern.</p>
    </div>`;
  const begin = Date.now();
  let stopped = false;
  for (;;) {
    await new Promise((resolve) => setTimeout(resolve, 1000));
    const seconds = Math.round((Date.now() - begin) / 1000);
    el("update-time").textContent = String(seconds);
    el("update-help").hidden = seconds < 120;
    try {
      const response = await fetch("/api/status", { cache: "no-store" });
      if (stopped && response.ok) break;
    } catch (error) {
      stopped = true;
    }
  }
  location.reload();
}
