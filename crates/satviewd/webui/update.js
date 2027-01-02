// Looks for a newer published version on GitHub and lets the start script load it.

const REPOSITORY = "FleXIT01/SAT-Viewer";
const UPDATE_CHECK_MS = 24 * 3600 * 1000;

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

async function checkQuietly(commit) {
  const last = Number(localStorage.getItem("update-check") || 0);
  if (!commit || Date.now() - last < UPDATE_CHECK_MS) return;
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
    if (!canUpdate) {
      message(`Neue Version verfügbar: https://github.com/${REPOSITORY}`, "warn");
      return;
    }
    const question = [
      "Neue Version laden? SAT-Viewer startet danach neu, das dauert einige Minuten.",
      "Im Terminal kann dein Passwort nötig sein.",
    ];
    if (state.recording) question.push("Die laufende Aufnahme endet.");
    if (!window.confirm(question.join("\n"))) return;
    stopPlayback();
    await getJson("/api/update", { method: "POST" });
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
  document.body.innerHTML =
    '<div class="empty">SAT-Viewer wird aktualisiert. Diese Seite lädt danach neu. ' +
    "Sieh im Terminal nach, ob dein Passwort gebraucht wird.</div>";
  let stopped = false;
  for (;;) {
    await new Promise((resolve) => setTimeout(resolve, 2000));
    try {
      const response = await fetch("/api/status", { cache: "no-store" });
      if (stopped && response.ok) break;
    } catch (error) {
      stopped = true;
    }
  }
  location.reload();
}
