"use strict";

// Access from phones, tablets and TVs at home.

function showLan(lan) {
  el("lan-enabled").checked = lan.enabled;
  el("lan-dlna").checked = lan.dlna;
  el("lan-details").hidden = !lan.enabled;
  el("lan-address").textContent = lan.address ? `http://${lan.address}` : "… einen Moment";
  let hint = lan.problem || "";
  if (!hint && lan.enabled && !lan.address) {
    hint = "Die Adresse erscheint nach ein paar Sekunden. Das geht nur, wenn SAT-Viewer über sein Symbol gestartet wurde.";
  }
  el("lan-hint").textContent = hint;
}

async function changeLan(changes) {
  try {
    const payload = await getJson(`/api/lan?${new URLSearchParams(changes)}`, { method: "POST" });
    el("lan-code").textContent = `${payload.code.slice(0, 4)}-${payload.code.slice(4)}`;
    await loadStatus();
  } catch (error) {
    el("lan-hint").textContent = `Nicht gespeichert: ${error.message || error}`;
  }
}

/** Other devices cannot change or end the program on the PC. */
function showRemote(remote) {
  document.body.classList.toggle("remote", remote);
}

el("lan-enabled").addEventListener("change", (event) =>
  changeLan({ enabled: event.target.checked ? "1" : "0" }),
);
el("lan-dlna").addEventListener("change", (event) =>
  changeLan({ dlna: event.target.checked ? "1" : "0" }),
);
el("lan-renew").addEventListener("click", () => changeLan({ renew: "1" }));
