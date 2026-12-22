<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { check as checkAppUpdate, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { callBackend, isTauriRuntime } from "../api/backend";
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

interface RouterRestartSchedule {
  enabled: boolean;
  intervalHours: number;
  nextRestartAtUnix: number | null;
  lastAttemptAtUnix: number | null;
  lastSuccessAtUnix: number | null;
  lastError: string | null;
}

const restartSchedule = ref<RouterRestartSchedule | null>(null);
const restartEnabledInput = ref(false);
const restartIntervalInput = ref(168);
const restartScheduleLoading = ref(false);
const restartScheduleSaving = ref(false);
const restartScheduleError = ref<string | null>(null);
const restartScheduleMessage = ref<string | null>(null);
let restartScheduleTimer: number | undefined;

function formatRestartTime(timestamp: number | null | undefined): string {
  if (!timestamp) return "Not available";
  return new Date(timestamp * 1000).toLocaleString("en-US", {
    dateStyle: "medium",
    timeStyle: "short",
  });
}

const nextRestartText = computed(() =>
  restartSchedule.value?.enabled
    ? formatRestartTime(restartSchedule.value.nextRestartAtUnix)
    : "Not scheduled"
);

const lastRestartText = computed(() =>
  formatRestartTime(restartSchedule.value?.lastSuccessAtUnix)
);

async function loadRouterRestartSchedule(syncInputs = false) {
  if (!isDesktop) return;
  restartScheduleLoading.value = true;
  try {
    const schedule = await callBackend<RouterRestartSchedule>("get_router_restart_schedule");
    restartSchedule.value = schedule;
    if (syncInputs) {
      restartEnabledInput.value = schedule.enabled;
      restartIntervalInput.value = schedule.intervalHours;
    }
    restartScheduleError.value = null;
  } catch (error) {
    restartScheduleError.value = String(error);
  } finally {
    restartScheduleLoading.value = false;
  }
}

async function saveRouterRestartSchedule() {
  const intervalHours = Number(restartIntervalInput.value);
  if (!Number.isInteger(intervalHours) || intervalHours < 1 || intervalHours > 8760) {
    restartScheduleError.value = "Choose an interval from 1 to 8,760 hours.";
    return;
  }

  if (restartEnabledInput.value && !restartSchedule.value?.enabled) {
    const confirmed = window.confirm(
      `Enable automatic router restarts every ${intervalHours} hours? The FRITZ!Box and all connected devices will temporarily lose network access. FritzBoxApp must remain open or minimized to the tray.`
    );
    if (!confirmed) return;
  }

  restartScheduleSaving.value = true;
  restartScheduleError.value = null;
  restartScheduleMessage.value = null;
  try {
    const schedule = await callBackend<RouterRestartSchedule>("save_router_restart_schedule", {
      enabled: restartEnabledInput.value,
      intervalHours,
    });
    restartSchedule.value = schedule;
    restartEnabledInput.value = schedule.enabled;
    restartIntervalInput.value = schedule.intervalHours;
    restartScheduleMessage.value = schedule.enabled
      ? "Restart schedule saved. The countdown starts now."
      : "Automatic router restarts are disabled.";
  } catch (error) {
    restartScheduleError.value = String(error);
  } finally {
    restartScheduleSaving.value = false;
  }
}

async function runAppUpdateCheck() {
  appUpdateChecking.value = true;
  appUpdateError.value = null;
  appUpdateMessage.value = null;
  availableAppUpdate.value = null;
  try {
    const update = await checkAppUpdate();
    if (update) {
      availableAppUpdate.value = update;
      appUpdateMessage.value = `New app version ${update.version} is available.`;
    } else {
      appUpdateMessage.value = "FritzBoxApp is up to date.";
    }
  } catch (err) {
    const msg = String(err);
    if (msg.includes("pubkey") || msg.includes("<OWNER>") || msg.includes("base64")) {
      appUpdateError.value =
        "The auto-updater still has placeholder settings. Enter your GitHub repository and Tauri public key in src-tauri/tauri.conf.json.";
    } else {
      appUpdateError.value = `App update check failed: ${msg}`;
    }
  } finally {
    appUpdateChecking.value = false;
  }
}

async function installAppUpdate() {
  const update = availableAppUpdate.value;
  if (!update) return;
  const confirmed = window.confirm(
    "This update comes from Syntafin's original project. Installing it will replace this standalone build and remove its custom changes. Continue?"
  );
  if (!confirmed) return;

  appUpdateInstalling.value = true;
  appUpdateError.value = null;
  appUpdateMessage.value = `Downloading version ${update.version}...`;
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
          appUpdateMessage.value = `Downloading version ${update.version} (${pct}%)...`;
        }
      } else if (event.event === "Finished") {
        appUpdateMessage.value = "Download complete — installing update...";
      }
    });
    await relaunch();
  } catch (err) {
    appUpdateMessage.value = null;
    appUpdateError.value = `Installation failed: ${String(err)}`;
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
  if (isDesktop) {
    void loadRouterRestartSchedule(true);
    restartScheduleTimer = window.setInterval(() => {
      void loadRouterRestartSchedule();
    }, 30_000);
  }
});

onBeforeUnmount(() => {
  if (restartScheduleTimer !== undefined) {
    window.clearInterval(restartScheduleTimer);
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
        <h1>System, updates & events</h1>
        <p>Device information, FRITZ!OS update check, and system event log.</p>
      </div>
      <button
        type="button"
        :disabled="fritz.systemLoading || fritz.deviceLogLoading"
        @click="refreshAll"
      >
        {{ fritz.systemLoading ? "Checking..." : "Refresh" }}
      </button>
    </header>

    <div v-if="fritz.systemError" class="notice error" role="alert">
      <div>Could not load system data: {{ fritz.systemError }}</div>
      <div class="notice-actions">
        <button type="button" class="small" @click="emit('open-connection')">
          Check connection
        </button>
      </div>
    </div>

    <p v-if="fritz.systemLoading && !fritz.system" class="empty-state" role="status">
      Loading system and update status from the FRITZ!Box...
    </p>

    <template v-if="fritz.system">
      <section class="panel" aria-labelledby="update-heading">
        <div class="panel-header">
          <h2 id="update-heading">FRITZ!OS update status</h2>
          <span
            class="status-tag"
            :class="fritz.system.updateInfo.upgradeAvailable ? 'warn' : 'ok'"
          >
            {{
              fritz.system.updateInfo.upgradeAvailable
                ? "Update available"
                : "Up to date"
            }}
          </span>
        </div>

        <dl class="meta-list">
          <dt>Installed version</dt>
          <dd class="tabular">{{ fritz.system.deviceInfo.softwareVersion }}</dd>

          <template v-if="fritz.system.updateInfo.upgradeAvailable">
            <dt>Available version</dt>
            <dd class="tabular">
              {{ fritz.system.updateInfo.availableVersion || "New version reported" }}
            </dd>
          </template>

          <template v-if="fritz.system.updateInfo.updateState">
            <dt>Update status</dt>
            <dd>{{ fritz.system.updateInfo.updateState }}</dd>
          </template>

          <template v-if="fritz.system.updateInfo.infoUrl">
            <dt>Release notes</dt>
            <dd>{{ fritz.system.updateInfo.infoUrl }}</dd>
          </template>
        </dl>
      </section>

      <section class="panel" aria-labelledby="device-heading">
        <h2 id="device-heading">FRITZ!Box information</h2>
        <dl class="meta-list">
          <dt>Model</dt>
          <dd>{{ fritz.system.deviceInfo.modelName }}</dd>

          <dt>Uptime</dt>
          <dd class="tabular">{{ formatUptime(fritz.system.deviceInfo.uptimeSeconds) }}</dd>

          <dt>Serial number</dt>
          <dd class="tabular">
            {{ fritz.system.deviceInfo.serialNumber || "Not reported" }}
          </dd>
        </dl>
      </section>

    </template>

    <section v-if="isDesktop" class="panel" aria-labelledby="router-restart-heading">
      <div class="panel-header">
        <h2 id="router-restart-heading">Automatic FRITZ!Box restart</h2>
        <span class="status-tag" :class="restartSchedule?.enabled ? 'warn' : 'neutral'">
          {{ restartScheduleLoading ? "Loading..." : restartSchedule?.enabled ? "Scheduled" : "Off" }}
        </span>
      </div>
      <p class="field-hint">
        Restart the router on a recurring hourly schedule. This requires a FRITZ!Box user with configuration permission.
        Keep the app running for the schedule to run. Closing the window keeps the app in the system tray when that setting is enabled.
      </p>

      <form class="form-grid router-restart-form" @submit.prevent="saveRouterRestartSchedule">
        <label class="checkbox-row">
          <input v-model="restartEnabledInput" type="checkbox" :disabled="restartScheduleSaving" />
          <span>Enable automatic router restarts</span>
        </label>
        <div class="field">
          <label for="router-restart-interval">Restart interval (hours)</label>
          <input
            id="router-restart-interval"
            v-model.number="restartIntervalInput"
            type="number"
            min="1"
            max="8760"
            step="1"
            :disabled="restartScheduleSaving"
          />
        </div>
        <button type="submit" :disabled="restartScheduleSaving || restartScheduleLoading">
          {{ restartScheduleSaving ? "Saving..." : "Save restart schedule" }}
        </button>
      </form>

      <dl v-if="restartSchedule" class="meta-list">
        <dt>Next restart</dt>
        <dd class="tabular">{{ nextRestartText }}</dd>
        <dt>Last confirmed restart</dt>
        <dd class="tabular">{{ lastRestartText }}</dd>
      </dl>

      <div v-if="restartScheduleError" class="notice error" role="alert">
        {{ restartScheduleError }}
      </div>
      <div v-else-if="restartSchedule?.lastError" class="notice error" role="alert">
        Last restart attempt could not be confirmed: {{ restartSchedule.lastError }}
      </div>
      <div v-else-if="restartScheduleMessage" class="notice ok" role="status">
        {{ restartScheduleMessage }}
      </div>
      <p class="field-hint">
        The network will be unavailable while the router restarts. The first restart is scheduled after the selected interval.
        If the app is closed at the scheduled time, that restart is skipped and the schedule resumes when you reopen the app.
        Changing the interval resets the countdown.
      </p>
    </section>

    <!-- App Auto-Updater (Desktop only) -->
    <section v-if="isDesktop" class="panel" aria-labelledby="app-update-heading">
      <div class="panel-header">
        <h2 id="app-update-heading">FritzBoxApp updates (auto-updater)</h2>
        <div class="actions">
          <button
            type="button"
            class="small"
            :disabled="appUpdateChecking || appUpdateInstalling"
            @click="runAppUpdateCheck"
          >
            {{ appUpdateChecking ? "Checking..." : "Check for app updates" }}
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
                ? "Installing and restarting..."
                : `Install version ${availableAppUpdate.version}`
            }}
          </button>
        </div>
      </div>

      <p class="field-hint">
        Updates currently come from Syntafin's original project. Installing an update replaces this standalone build with the upstream version.
      </p>

      <div v-if="appUpdateError" class="notice error" role="alert" style="margin-bottom: 0">
        {{ appUpdateError }}
      </div>

      <div v-else-if="appUpdateMessage" class="notice ok" role="status" style="margin-bottom: 0">
        {{ appUpdateMessage }}
      </div>

      <p v-else class="empty-state">
        Checks GitHub Releases for signed FritzBoxApp updates. You can choose when to install them.
      </p>
    </section>

    <!-- Event Log -->
    <section class="panel" aria-labelledby="log-heading">
      <div class="panel-header">
        <h2 id="log-heading">Event log ({{ filteredLog.length }})</h2>
      </div>

      <div v-if="fritz.deviceLogError" class="notice error" role="alert">
        Could not load event log: {{ fritz.deviceLogError }}
      </div>

      <div class="toolbar">
        <input
          v-model="logSearch"
          type="search"
          aria-label="Search event log"
          placeholder="Filter by keyword or time (e.g. Wi-Fi, DSL, login)..."
        />
      </div>

      <p
        v-if="fritz.deviceLogLoading && fritz.deviceLog.length === 0"
        class="empty-state"
        role="status"
      >
        Loading event log from the FRITZ!Box...
      </p>

      <p v-else-if="filteredLog.length === 0" class="empty-state">
        No matching event log entries found.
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
