<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useConnectionStore } from "./stores/connection";
import { useFritzStore } from "./stores/fritz";
import { useTelephonyStore } from "./stores/telephony";
import { useThemeStore, type ThemePreference } from "./stores/theme";
import OverviewView from "./views/OverviewView.vue";
import InternetView from "./views/InternetView.vue";
import HostsView from "./views/HostsView.vue";
import SmartHomeView from "./views/SmartHomeView.vue";
import TelephonyView from "./views/TelephonyView.vue";
import SystemView from "./views/SystemView.vue";
import ConnectionView from "./views/ConnectionView.vue";

type NavKey = "overview" | "internet" | "hosts" | "smarthome" | "telephony" | "system" | "connection";

const activeView = ref<NavKey>("overview");
const connection = useConnectionStore();
const fritz = useFritzStore();
const telephony = useTelephonyStore();
const theme = useThemeStore();

const navItems: { key: NavKey; label: string }[] = [
  { key: "overview", label: "Übersicht" },
  { key: "internet", label: "Internet" },
  { key: "hosts", label: "Heimnetz" },
  { key: "smarthome", label: "Smart Home" },
  { key: "telephony", label: "Telefonie" },
  { key: "system", label: "System" },
  { key: "connection", label: "Verbindung" },
];

const themeOptions: { value: ThemePreference; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Hell" },
  { value: "dark", label: "Dunkel" },
];

onMounted(async () => {
  theme.init();
  await connection.loadSettings();
  if (!connection.hasStoredPassword) {
    activeView.value = "connection";
  } else {
    fritz.startLiveThroughput();
    telephony.startCallMonitorListeners();
  }
});

function openConnection() {
  activeView.value = "connection";
}
</script>

<template>
  <div class="app-shell">
    <aside class="sidebar" aria-label="Hauptnavigation">
      <div>
        <div class="brand">
          <p class="brand-name">FritzBoxApp</p>
          <p class="brand-host tabular">{{ connection.host || "Nicht konfiguriert" }}</p>
        </div>

        <nav class="nav-list">
          <button
            v-for="item in navItems"
            :key="item.key"
            type="button"
            class="nav-item"
            :class="{ active: activeView === item.key }"
            :aria-current="activeView === item.key ? 'page' : undefined"
            @click="activeView = item.key"
          >
            <span>{{ item.label }}</span>
            <span
              v-if="item.key === 'hosts' && fritz.hosts.length > 0"
              class="status-tag neutral tabular"
            >
              {{ fritz.activeHostCount }}
            </span>
            <span
              v-else-if="item.key === 'telephony' && telephony.activeCalls.length > 0"
              class="status-tag warn"
            >
              Aktiv
            </span>
            <span
              v-else-if="item.key === 'telephony' && telephony.unreadTamCount > 0"
              class="status-tag warn tabular"
            >
              {{ telephony.unreadTamCount }} AB
            </span>
            <span
              v-else-if="item.key === 'system' && fritz.system?.updateInfo.upgradeAvailable"
              class="status-tag warn"
            >
              Update
            </span>
          </button>
        </nav>
      </div>

      <div class="sidebar-footer">
        <span class="theme-label">Erscheinungsbild</span>
        <div class="theme-group" role="group" aria-label="Farbmodus wählen">
          <button
            v-for="opt in themeOptions"
            :key="opt.value"
            type="button"
            class="theme-btn"
            :class="{ active: theme.preference === opt.value }"
            :aria-pressed="theme.preference === opt.value"
            @click="theme.setPreference(opt.value)"
          >
            {{ opt.label }}
          </button>
        </div>
      </div>
    </aside>

    <main class="content">
      <OverviewView v-if="activeView === 'overview'" @navigate="(t) => (activeView = t)" />
      <InternetView v-else-if="activeView === 'internet'" @open-connection="openConnection" />
      <HostsView v-else-if="activeView === 'hosts'" @open-connection="openConnection" />
      <SmartHomeView v-else-if="activeView === 'smarthome'" @open-connection="openConnection" />
      <TelephonyView v-else-if="activeView === 'telephony'" @open-connection="openConnection" />
      <SystemView v-else-if="activeView === 'system'" @open-connection="openConnection" />
      <ConnectionView v-else />
    </main>
  </div>
</template>
