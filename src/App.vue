<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import {
  checkWebAuth,
  clearWebToken,
  getWebToken,
  isTauriRuntime,
  setWebToken,
} from "./api/backend";
import { useAppMonitorStore } from "./stores/appMonitor";
import { useConnectionStore } from "./stores/connection";
import { useFritzStore } from "./stores/fritz";
import { useTelephonyStore } from "./stores/telephony";
import { useThemeStore, type ThemePreference } from "./stores/theme";
import OverviewView from "./views/OverviewView.vue";
import InternetView from "./views/InternetView.vue";
import AppMonitorView from "./views/AppMonitorView.vue";
import HostsView from "./views/HostsView.vue";
import SmartHomeView from "./views/SmartHomeView.vue";
import TelephonyView from "./views/TelephonyView.vue";
import SystemView from "./views/SystemView.vue";
import ConnectionView from "./views/ConnectionView.vue";
import DnsFilterView from "./views/DnsFilterView.vue";

type NavKey =
  | "overview"
  | "internet"
  | "apps"
  | "hosts"
  | "smarthome"
  | "dnsfilter"
  | "telephony"
  | "system"
  | "connection";

const isDesktop = isTauriRuntime();
const activeView = ref<NavKey>("overview");
const appMonitor = useAppMonitorStore();
const connection = useConnectionStore();
const fritz = useFritzStore();
const telephony = useTelephonyStore();
const theme = useThemeStore();

// WebUI auth state
const webBooting = ref(!isDesktop);
const webAuthRequired = ref(false);
const webAuthError = ref<string | null>(null);
const webTokenInput = ref("");
const webLoggingIn = ref(false);
const hasWebToken = ref(!isDesktop && Boolean(getWebToken()));

const allNavItems: { key: NavKey; label: string }[] = [
  { key: "overview", label: "Overview" },
  { key: "internet", label: "Internet" },
  { key: "apps", label: "Applications" },
  { key: "hosts", label: "Home network" },
  { key: "smarthome", label: "Smart Home" },
  { key: "dnsfilter", label: "DNS ad blocking" },
  { key: "telephony", label: "Telephony" },
  { key: "system", label: "System" },
  { key: "connection", label: "Connection" },
];

const navItems = computed(() =>
  isDesktop
    ? allNavItems
    : allNavItems.filter((item) => item.key !== "connection" && item.key !== "apps")
);

const themeOptions: { value: ThemePreference; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

function onWebUnauthorized() {
  if (!isDesktop) {
    webAuthRequired.value = true;
    webAuthError.value = "Session expired or API token is invalid.";
  }
}

async function initWebSession() {
  webBooting.value = true;
  webAuthError.value = null;
  const status = await checkWebAuth();
  webBooting.value = false;
  if (status.ok) {
    webAuthRequired.value = false;
    connection.host = status.fritzHost || "fritz.box";
    connection.hasStoredPassword = true;
    hasWebToken.value = Boolean(getWebToken());
    fritz.startLiveThroughput();
    telephony.startCallMonitorListeners();
  } else if (status.authRequired) {
    webAuthRequired.value = true;
    webAuthError.value = status.error || null;
  } else {
    webAuthRequired.value = true;
    webAuthError.value = status.error || "Server is unreachable.";
  }
}

async function submitWebLogin() {
  webLoggingIn.value = true;
  webAuthError.value = null;
  setWebToken(webTokenInput.value);
  const status = await checkWebAuth();
  webLoggingIn.value = false;
  if (status.ok) {
    webTokenInput.value = "";
    webAuthRequired.value = false;
    connection.host = status.fritzHost || "fritz.box";
    connection.hasStoredPassword = true;
    hasWebToken.value = Boolean(getWebToken());
    fritz.startLiveThroughput();
    telephony.startCallMonitorListeners();
  } else {
    clearWebToken();
    hasWebToken.value = false;
    webAuthError.value = status.error || "Invalid API token.";
  }
}

function logoutWeb() {
  clearWebToken();
  hasWebToken.value = false;
  webAuthRequired.value = true;
  webAuthError.value = null;
}

onMounted(async () => {
  theme.init();
  if (isDesktop) {
    appMonitor.startListeners();
    await connection.loadSettings();
    if (!connection.hasStoredPassword) {
      activeView.value = "connection";
    } else {
      fritz.startLiveThroughput();
      telephony.startCallMonitorListeners();
    }
  } else {
    window.addEventListener("fritz-web-unauthorized", onWebUnauthorized);
    await initWebSession();
  }
});

onUnmounted(() => {
  if (!isDesktop) {
    window.removeEventListener("fritz-web-unauthorized", onWebUnauthorized);
  }
});

function openConnection() {
  if (isDesktop) {
    activeView.value = "connection";
  } else {
    initWebSession();
  }
}
</script>

<template>
  <div v-if="!isDesktop && webBooting" class="web-login-shell">
    <section class="panel web-login-card">
      <h1>FritzBoxApp WebUI</h1>
      <p class="empty-state" role="status">Checking connection to the server...</p>
    </section>
  </div>

  <div v-else-if="!isDesktop && webAuthRequired" class="web-login-shell">
    <section class="panel web-login-card" aria-labelledby="web-login-heading">
      <h1 id="web-login-heading">FritzBoxApp WebUI</h1>
      <p class="field-hint" style="margin: 0 0 1rem">
        This server is protected by an API token. Enter the configured
        <code>API token</code> to sign in.
      </p>

      <div v-if="webAuthError" class="notice error" role="alert">
        {{ webAuthError }}
      </div>

      <form class="form-grid" @submit.prevent="submitWebLogin">
        <div class="field">
          <label for="web-api-token">API token</label>
          <input
            id="web-api-token"
            v-model="webTokenInput"
            type="password"
            placeholder="API token from the server container"
            autocomplete="current-password"
            required
          />
        </div>
        <div class="actions">
          <button type="submit" class="primary" :disabled="webLoggingIn || !webTokenInput.trim()">
            {{ webLoggingIn ? "Checking..." : "Sign in" }}
          </button>
        </div>
      </form>
    </section>
  </div>

  <div v-else class="app-shell">
    <aside class="sidebar" aria-label="Main navigation">
      <div>
        <div class="brand">
          <p class="brand-name">FritzBoxApp</p>
          <p class="brand-host tabular">{{ connection.host || "Not configured" }}</p>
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
              v-if="item.key === 'apps' && appMonitor.unacknowledgedCount > 0"
              class="status-tag warn tabular"
            >
              {{ appMonitor.unacknowledgedCount }}
            </span>
            <span
              v-else-if="item.key === 'hosts' && fritz.hosts.length > 0"
              class="status-tag neutral tabular"
            >
              {{ fritz.activeHostCount }}
            </span>
            <span
              v-else-if="item.key === 'telephony' && telephony.activeCalls.length > 0"
              class="status-tag warn"
            >
              Active
            </span>
            <span
              v-else-if="item.key === 'telephony' && telephony.unreadTamCount > 0"
              class="status-tag warn tabular"
            >
              {{ telephony.unreadTamCount }} voicemail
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
        <span class="theme-label">Appearance</span>
        <div class="theme-group" role="group" aria-label="Choose color mode">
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
        <button
          v-if="!isDesktop && hasWebToken"
          type="button"
          class="small"
          style="width: 100%; margin-top: 0.6rem"
          @click="logoutWeb"
        >
          Sign out
        </button>
      </div>
    </aside>

    <main class="content">
      <OverviewView v-if="activeView === 'overview'" @navigate="(t) => (activeView = t)" />
      <InternetView v-else-if="activeView === 'internet'" @open-connection="openConnection" />
      <AppMonitorView v-else-if="activeView === 'apps' && isDesktop" />
      <HostsView v-else-if="activeView === 'hosts'" @open-connection="openConnection" />
      <SmartHomeView v-else-if="activeView === 'smarthome'" @open-connection="openConnection" />
      <DnsFilterView v-else-if="activeView === 'dnsfilter'" @open-connection="openConnection" />
      <TelephonyView v-else-if="activeView === 'telephony'" @open-connection="openConnection" />
      <SystemView v-else-if="activeView === 'system'" @open-connection="openConnection" />
      <ConnectionView v-else-if="isDesktop" />
    </main>
  </div>
</template>
