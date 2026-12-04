<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue";
import { check as checkAppUpdate, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { isTauriRuntime } from "../api/backend";
import { useFritzStore } from "../stores/fritz";
import { formatUptime } from "../utils/format";

const isDesktop = isTauriRuntime();

const emit = defineEmits<{
  (e: "open-connection"): void;
}>();

const fritz = useFritzStore();
const logSearch = ref("");

const appUpdateChecking = ref(false);
const appUpdateInstalling = ref(false);
const appUpdateMessage = ref<string | null>(null);
const appUpdateError = ref<string | null>(null);
const availableAppUpdate = shallowRef<Update | null>(null);

async function runAppUpdateCheck() {
  appUpdateChecking.value = true;
  appUpdateError.value = null;
  appUpdateMessage.value = null;
  availableAppUpdate.value = null;
  try {
    const update = await checkAppUpdate();
    if (update) {
      availableAppUpdate.value = update;
      appUpdateMessage.value = `Neue App-Version ${update.version} verfügbar.`;
    } else {
      appUpdateMessage.value = "FritzBoxApp ist auf dem neuesten Stand.";
    }
  } catch (err) {
    const msg = String(err);
    if (msg.includes("pubkey") || msg.includes("<OWNER>") || msg.includes("base64")) {
      appUpdateError.value =
        "Auto-Updater ist noch mit Platzhaltern konfiguriert. Trage dein GitHub-Repo und deinen Tauri-Public-Key in src-tauri/tauri.conf.json ein.";
    } else {
      appUpdateError.value = `App-Update-Prüfung fehlgeschlagen: ${msg}`;
    }
  } finally {
    appUpdateChecking.value = false;
  }
}

async function installAppUpdate() {
  const update = availableAppUpdate.value;
  if (!update) return;
  appUpdateInstalling.value = true;
  appUpdateError.value = null;
  appUpdateMessage.value = `Lade Version ${update.version} herunter...`;
  try {
    let downloaded = 0;
    let contentLength = 0;
    await update.downloadAndInstall((event) => {
      if (event.event === "Started") {
        contentLength = event.data.contentLength ?? 0;
      } else if (event.event === "Progress") {
        downloaded += event.data.chunkLength;
        if (contentLength > 0) {
          const pct = Math.min(100, Math.round((downloaded / contentLength) * 100));
          appUpdateMessage.value = `Lade Version ${update.version} herunter (${pct} %)...`;
        }
      } else if (event.event === "Finished") {
        appUpdateMessage.value = "Download abgeschlossen – installiere Update...";
      }
    });
    await relaunch();
  } catch (err) {
    appUpdateMessage.value = null;
    appUpdateError.value = `Installation fehlgeschlagen: ${String(err)}`;
  } finally {
    appUpdateInstalling.value = false;
  }
}

onMounted(() => {
  if (!fritz.system && !fritz.systemLoading) {
    fritz.fetchSystem();
  }
  if (fritz.deviceLog.length === 0 && !fritz.deviceLogLoading) {
    fritz.fetchDeviceLog();
  }
});

const filteredLog = computed(() => {
  const q = logSearch.value.trim().toLowerCase();
  if (!q) return fritz.deviceLog;
  return fritz.deviceLog.filter(
    (entry) =>
      entry.message.toLowerCase().includes(q) ||
      entry.timestamp.toLowerCase().includes(q)
  );
});

function refreshAll() {
  fritz.fetchSystem();
  fritz.fetchDeviceLog();
}
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>System, Updates & Ereignisse</h1>
        <p>Gerätedaten, FRITZ!OS-Update-Prüfung und System-Ereignislog.</p>
      </div>
      <button
        type="button"
        :disabled="fritz.systemLoading || fritz.deviceLogLoading"
        @click="refreshAll"
      >
        {{ fritz.systemLoading ? "Prüft..." : "Aktualisieren" }}
      </button>
    </header>

    <div v-if="fritz.systemError" class="notice error" role="alert">
      <div>Systemdaten konnten nicht geladen werden: {{ fritz.systemError }}</div>
      <div class="notice-actions">
        <button type="button" class="small" @click="emit('open-connection')">
          Verbindung prüfen
        </button>
      </div>
    </div>

    <p v-if="fritz.systemLoading && !fritz.system" class="empty-state" role="status">
      System- und Update-Status werden von der FRITZ!Box abgefragt...
    </p>

    <template v-if="fritz.system">
      <section class="panel" aria-labelledby="update-heading">
        <div class="panel-header">
          <h2 id="update-heading">FRITZ!OS-Update-Status</h2>
          <span
            class="status-tag"
            :class="fritz.system.updateInfo.upgradeAvailable ? 'warn' : 'ok'"
          >
            {{
              fritz.system.updateInfo.upgradeAvailable
                ? "Update verfügbar"
                : "Auf dem neuesten Stand"
            }}
          </span>
        </div>

        <dl class="meta-list">
          <dt>Installierte Version</dt>
          <dd class="tabular">{{ fritz.system.deviceInfo.softwareVersion }}</dd>

          <template v-if="fritz.system.updateInfo.upgradeAvailable">
            <dt>Verfügbare Version</dt>
            <dd class="tabular">
              {{ fritz.system.updateInfo.availableVersion || "Neue Version gemeldet" }}
            </dd>
          </template>

          <template v-if="fritz.system.updateInfo.updateState">
            <dt>Update-Zustand</dt>
            <dd>{{ fritz.system.updateInfo.updateState }}</dd>
          </template>

          <template v-if="fritz.system.updateInfo.infoUrl">
            <dt>Versionshinweise</dt>
            <dd>{{ fritz.system.updateInfo.infoUrl }}</dd>
          </template>
        </dl>
      </section>

      <section class="panel" aria-labelledby="device-heading">
        <h2 id="device-heading">FRITZ!Box-Informationen</h2>
        <dl class="meta-list">
          <dt>Modell</dt>
          <dd>{{ fritz.system.deviceInfo.modelName }}</dd>

          <dt>Laufzeit</dt>
          <dd class="tabular">{{ formatUptime(fritz.system.deviceInfo.uptimeSeconds) }}</dd>

          <dt>Seriennummer</dt>
          <dd class="tabular">
            {{ fritz.system.deviceInfo.serialNumber || "Nicht gemeldet" }}
          </dd>
        </dl>
      </section>
    </template>

    <!-- App Auto-Updater (Desktop only) -->
    <section v-if="isDesktop" class="panel" aria-labelledby="app-update-heading">
      <div class="panel-header">
        <h2 id="app-update-heading">FritzBoxApp-Updates (Auto-Updater)</h2>
        <div class="actions">
          <button
            type="button"
            class="small"
            :disabled="appUpdateChecking || appUpdateInstalling"
            @click="runAppUpdateCheck"
          >
            {{ appUpdateChecking ? "Prüft..." : "Nach App-Update suchen" }}
          </button>
          <button
            v-if="availableAppUpdate"
            type="button"
            class="small primary"
            :disabled="appUpdateInstalling"
            @click="installAppUpdate"
          >
            {{
              appUpdateInstalling
                ? "Installiert & startet neu..."
                : `Version ${availableAppUpdate.version} installieren`
            }}
          </button>
        </div>
      </div>

      <div v-if="appUpdateError" class="notice error" role="alert" style="margin-bottom: 0">
        {{ appUpdateError }}
      </div>

      <div v-else-if="appUpdateMessage" class="notice ok" role="status" style="margin-bottom: 0">
        {{ appUpdateMessage }}
      </div>

      <p v-else class="empty-state">
        Prüft GitHub Releases auf signierte Updates für FritzBoxApp und installiert sie auf Wunsch automatisch.
      </p>
    </section>

    <!-- Event Log -->
    <section class="panel" aria-labelledby="log-heading">
      <div class="panel-header">
        <h2 id="log-heading">Ereignislog ({{ filteredLog.length }})</h2>
      </div>

      <div v-if="fritz.deviceLogError" class="notice error" role="alert">
        Ereignislog konnte nicht geladen werden: {{ fritz.deviceLogError }}
      </div>

      <div class="toolbar">
        <input
          v-model="logSearch"
          type="search"
          aria-label="Ereignislog durchsuchen"
          placeholder="Nach Stichwort oder Uhrzeit filtern (z. B. WLAN, DSL, Anmeldung)..."
        />
      </div>

      <p
        v-if="fritz.deviceLogLoading && fritz.deviceLog.length === 0"
        class="empty-state"
        role="status"
      >
        Ereignislog wird von der FRITZ!Box geladen...
      </p>

      <p v-else-if="filteredLog.length === 0" class="empty-state">
        Keine passenden Einträge im Ereignislog gefunden.
      </p>

      <div v-else class="log-list">
        <div v-for="(entry, idx) in filteredLog" :key="idx" class="log-row">
          <span class="log-time tabular">{{ entry.timestamp || "-" }}</span>
          <span class="log-msg">{{ entry.message }}</span>
        </div>
      </div>
    </section>
  </div>
</template>
