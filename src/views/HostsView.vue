<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useFritzStore } from "../stores/fritz";
import { formatInterfaceLabel, formatUptime } from "../utils/format";

const emit = defineEmits<{
  (e: "open-connection"): void;
}>();

const fritz = useFritzStore();
const searchQuery = ref("");
const onlyActive = ref(true);
const revealedPassphrases = ref<Record<number, boolean>>({});
const revealedQr = ref<Record<number, boolean>>({});

onMounted(() => {
  if (fritz.hosts.length === 0 && !fritz.hostsLoading) {
    fritz.fetchHosts();
  }
  if (fritz.wlanNetworks.length === 0 && !fritz.wlanLoading) {
    fritz.fetchWlanNetworks();
  }
  fritz.fetchDevicePresence();
});

const presenceByMac = computed(() => {
  const map = new Map<string, number>();
  for (const p of fritz.devicePresence) {
    map.set(p.mac.toUpperCase(), p.totalOnlineSecs);
  }
  return map;
});

function onlineTimeLabel(mac: string): string | null {
  if (!mac) return null;
  const secs = presenceByMac.value.get(mac.toUpperCase());
  if (!secs || secs < 60) return null;
  return formatUptime(secs);
}

const filteredHosts = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  return fritz.hosts.filter((host) => {
    if (onlyActive.value && !host.active) {
      return false;
    }
    if (!q) {
      return true;
    }
    return (
      host.name.toLowerCase().includes(q) ||
      host.ipAddress.toLowerCase().includes(q) ||
      host.macAddress.toLowerCase().includes(q) ||
      (host.meshParent || "").toLowerCase().includes(q) ||
      (host.wifiBand || "").toLowerCase().includes(q) ||
      formatInterfaceLabel(host.interfaceType).toLowerCase().includes(q)
    );
  });
});

function refreshAll() {
  fritz.fetchHosts();
  fritz.fetchWlanNetworks();
  fritz.fetchDevicePresence();
}
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Heimnetz & WLAN</h1>
        <p class="tabular">
          {{ fritz.activeHostCount }} aktiv von {{ fritz.hosts.length }} bekannten Geräten.
        </p>
      </div>
      <button type="button" :disabled="fritz.hostsLoading || fritz.wlanLoading" @click="refreshAll">
        {{ fritz.hostsLoading ? "Lädt..." : "Aktualisieren" }}
      </button>
    </header>

    <!-- All WLAN Networks (Regular + Guest) -->
    <section class="panel" aria-labelledby="wlan-heading">
      <div class="panel-header">
        <h2 id="wlan-heading">WLAN & Gäste-WLAN</h2>
      </div>

      <div v-if="fritz.wlanError" class="notice error" role="alert">
        WLAN-Daten konnten nicht abgefragt werden: {{ fritz.wlanError }}
      </div>

      <p v-else-if="fritz.wlanLoading && fritz.wlanNetworks.length === 0" class="empty-state" role="status">
        WLAN-Konfiguration wird von der FRITZ!Box geladen...
      </p>

      <div v-else class="smart-grid">
        <article
          v-for="wlan in fritz.wlanNetworks"
          :key="wlan.info.serviceIndex"
          class="smart-card"
        >
          <div class="smart-card-head">
            <div>
              <h2>{{ wlan.info.label }}</h2>
              <p class="smart-product">
                {{ wlan.info.ssid }}
                <template v-if="wlan.info.channel"> · Kanal {{ wlan.info.channel }}</template>
              </p>
            </div>
            <span class="status-tag" :class="wlan.info.enabled ? 'ok' : 'neutral'">
              {{ wlan.info.enabled ? "Aktiv" : "Aus" }}
            </span>
          </div>

          <dl class="smart-metrics">
            <div v-if="wlan.info.passphrase" class="smart-metric-item">
              <dt>Schlüssel</dt>
              <dd class="tabular">
                {{
                  revealedPassphrases[wlan.info.serviceIndex]
                    ? wlan.info.passphrase
                    : "••••••••••••"
                }}
              </dd>
            </div>
          </dl>

          <div
            v-if="wlan.info.enabled && wlan.qrSvg && revealedQr[wlan.info.serviceIndex]"
            class="qr-box"
            :aria-label="`QR-Code für ${wlan.info.label}`"
          >
            <div class="qr-svg" v-html="wlan.qrSvg"></div>
            <span class="field-hint">Mit Handykamera scannen</span>
          </div>

          <div class="actions">
            <button
              type="button"
              class="small"
              :class="wlan.info.enabled ? '' : 'primary'"
              :disabled="fritz.wlanSwitchingIndex === wlan.info.serviceIndex"
              @click="fritz.toggleWlan(wlan.info.serviceIndex, !wlan.info.enabled)"
            >
              <template v-if="fritz.wlanSwitchingIndex === wlan.info.serviceIndex">
                Schaltet...
              </template>
              <template v-else>
                {{ wlan.info.enabled ? "Ausschalten" : "Einschalten" }}
              </template>
            </button>

            <button
              v-if="wlan.info.passphrase"
              type="button"
              class="small"
              @click="
                revealedPassphrases[wlan.info.serviceIndex] =
                  !revealedPassphrases[wlan.info.serviceIndex]
              "
            >
              {{ revealedPassphrases[wlan.info.serviceIndex] ? "Schlüssel verbergen" : "Schlüssel" }}
            </button>

            <button
              v-if="wlan.info.enabled && wlan.qrSvg"
              type="button"
              class="small"
              @click="revealedQr[wlan.info.serviceIndex] = !revealedQr[wlan.info.serviceIndex]"
            >
              {{ revealedQr[wlan.info.serviceIndex] ? "QR verbergen" : "QR-Code" }}
            </button>
          </div>
        </article>
      </div>
    </section>

    <div v-if="fritz.hostsError" class="notice error" role="alert">
      <div>Geräteliste konnte nicht geladen werden: {{ fritz.hostsError }}</div>
      <div class="notice-actions">
        <button type="button" class="small" @click="emit('open-connection')">
          Verbindung prüfen
        </button>
      </div>
    </div>

    <div
      v-if="fritz.wolStatus"
      class="notice"
      :class="fritz.wolStatus.ok ? 'ok' : 'error'"
      role="status"
    >
      {{ fritz.wolStatus.message }}
    </div>

    <section class="panel" aria-labelledby="hosts-heading">
      <h2 id="hosts-heading">Bekannte Netzwerkgeräte</h2>
      <div class="toolbar">
        <input
          v-model="searchQuery"
          type="search"
          aria-label="Geräte durchsuchen"
          placeholder="Nach Name, IP, MAC oder Verbindung filtern..."
        />
        <label class="checkbox-row">
          <input v-model="onlyActive" type="checkbox" />
          <span>Nur aktive Geräte anzeigen</span>
        </label>
      </div>

      <p v-if="fritz.hostsLoading && fritz.hosts.length === 0" class="empty-state" role="status">
        Netzwerkgeräte werden von der FRITZ!Box abgerufen...
      </p>

      <p v-else-if="filteredHosts.length === 0" class="empty-state">
        Keine Geräte passend zum aktuellen Filter gefunden.
      </p>

      <div v-else class="table-wrap">
        <table class="data-table">
          <thead>
            <tr>
              <th>Gerät</th>
              <th>Status</th>
              <th>IP-Adresse</th>
              <th>Verbindung & Mesh</th>
              <th>MAC / Online-Zeit</th>
              <th>Aktionen</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="host in filteredHosts" :key="host.macAddress || host.ipAddress || host.name">
              <td>
                <strong>{{ host.name }}</strong>
                <span v-if="host.isGuest" class="status-tag neutral" style="margin-left: 0.4rem">
                  Gast
                </span>
                <span v-if="host.disallowed" class="status-tag error" style="margin-left: 0.4rem">
                  Gesperrt
                </span>
              </td>
              <td>
                <span class="status-tag" :class="host.active ? 'ok' : 'neutral'">
                  {{ host.active ? "Aktiv" : "Inaktiv" }}
                </span>
              </td>
              <td class="tabular">{{ host.ipAddress || "Keine IP" }}</td>
              <td class="tabular">
                <div>
                  {{ formatInterfaceLabel(host.interfaceType) }}
                  <span v-if="host.wifiBand" style="color: var(--text-muted)">
                    · {{ host.wifiBand }}
                  </span>
                  <span v-if="host.rxSpeedMbps || host.txSpeedMbps" style="color: var(--text-muted)">
                    (↓{{ host.rxSpeedMbps ?? "–" }} / ↑{{ host.txSpeedMbps ?? "–" }} Mbit/s)
                  </span>
                  <span v-else-if="host.speedMbps" style="color: var(--text-muted)">
                    ({{ host.speedMbps }} Mbit/s)
                  </span>
                </div>
                <div v-if="host.meshParent" class="field-hint">
                  via {{ host.meshParent }}
                </div>
              </td>
              <td class="tabular">
                <div>{{ host.macAddress || "Nicht gemeldet" }}</div>
                <div v-if="onlineTimeLabel(host.macAddress)" class="field-hint">
                  Erfasst: {{ onlineTimeLabel(host.macAddress) }}
                </div>
              </td>
              <td>
                <div class="actions">
                  <button
                    v-if="host.macAddress"
                    type="button"
                    class="small"
                    @click="fritz.wakeHost(host.macAddress, host.name)"
                  >
                    WoL
                  </button>
                  <button
                    v-if="host.ipAddress"
                    type="button"
                    class="small"
                    :class="host.disallowed ? 'primary' : ''"
                    :disabled="fritz.hostActionIp === host.ipAddress"
                    @click="fritz.toggleHostWanAccess(host.ipAddress, !host.disallowed, host.name)"
                  >
                    {{ host.disallowed ? "Freigeben" : "Sperren" }}
                  </button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>
  </div>
</template>
