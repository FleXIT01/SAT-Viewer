"use strict";

// Reminders before a programme begins. They are kept in this browser and show
// up as long as SAT-Viewer is open in it.

const REMIND_BEFORE_SECONDS = 120;

function loadReminders() {
  try {
    const known = JSON.parse(localStorage.getItem("reminders") || "[]");
    return known.filter((reminder) => reminder.end > unixNow());
  } catch (error) {
    return [];
  }
}

function saveReminders(reminders) {
  localStorage.setItem("reminders", JSON.stringify(reminders));
  renderReminders();
}

function reminderFor(service, event) {
  return loadReminders().find(
    (reminder) => reminder.service === service.id && reminder.start === event.start_unix,
  );
}

async function toggleReminder(service, event) {
  const others = loadReminders().filter(
    (reminder) => reminder.service !== service.id || reminder.start !== event.start_unix,
  );
  if (reminderFor(service, event)) {
    saveReminders(others);
    notice("Erinnerung gelöscht.", "ok");
    return;
  }
  const end = event.start_unix + event.duration_seconds;
  const reminder = { service: service.id, name: event.name, start: event.start_unix, end };
  saveReminders([...others, reminder].sort((a, b) => a.start - b.start));
  notice(`Erinnerung für „${event.name}“ gespeichert. SAT-Viewer muss dann im Browser offen sein.`, "ok");
  // With it, the reminder is also visible above other windows.
  if (window.Notification?.permission === "default") await Notification.requestPermission();
}

function renderReminders() {
  const reminders = loadReminders();
  el("reminder-section").hidden = !reminders.length;
  el("reminder-list").replaceChildren(
    ...reminders.map((reminder) => {
      const row = document.createElement("div");
      row.className = "row epg-row series-row";
      const name = document.createElement("span");
      name.className = "epg-name";
      const channel = state.services.find((service) => service.id === reminder.service);
      name.textContent = `${reminder.name} – ${channel?.name || "unbekannter Sender"}`;
      const time = document.createElement("span");
      time.className = "epg-duration";
      time.textContent = formatTime(reminder.start);
      const remove = document.createElement("button");
      remove.className = "button ghost small";
      remove.textContent = "Löschen";
      remove.addEventListener("click", () =>
        saveReminders(
          loadReminders().filter(
            (known) => known.service !== reminder.service || known.start !== reminder.start,
          ),
        ),
      );
      row.append(name, time, remove);
      return row;
    }),
  );
}

function checkReminders() {
  const reminders = loadReminders();
  const due = reminders.find((reminder) => reminder.start - REMIND_BEFORE_SECONDS <= unixNow());
  if (!due || el("reminder-dialog").open) return;
  saveReminders(reminders.filter((reminder) => reminder !== due));
  const service = state.services.find((known) => known.id === due.service);
  if (!service) return;
  const text = `${clock(due.start)} auf ${service.name}`;
  const watch = () => {
    el("reminder-dialog").close();
    window.focus();
    showView("live");
    void startPlayback(service);
  };
  el("reminder-title").textContent = due.name;
  el("reminder-text").textContent = text;
  el("reminder-watch").onclick = watch;
  el("reminder-dialog").showModal();
  if (window.Notification?.permission === "granted") {
    const shown = new Notification(due.name, { body: text, requireInteraction: true });
    shown.onclick = () => {
      shown.close();
      watch();
    };
  }
}

setInterval(checkReminders, 5000);
