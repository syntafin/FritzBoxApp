<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useFritzStore } from "../stores/fritz";
import { useTelephonyStore, type CallEntry } from "../stores/telephony";
import {
  formatBitRate,
  formatByteRateAsMbit,
  formatTotalBytes,
  formatUptime,
} from "../utils/format";

export type OverviewTarget = "internet" | "hosts" | "smarthome" | "telephony" | "system" | "connection";

const emit = defineEmits<{
  (e: "navigate", target: OverviewTarget): void;
}>();

const fritz = useFritzStore();
const telephony = useTelephonyStore();
const refreshing = ref(false);
const copiedField = ref<string | null>(null);

async function refreshAll() {
  refreshing.value = true;
  await Promise.allSettled([
    fritz.fetchInternet(),
    fritz.fetchVolumeHistory("day"),
    fritz.fetchSmartHome(),
    fritz.fetchHosts(),
    fritz.fetchSystem(),
    telephony.fetchCalls(),
    telephony.fetchTam(),
    telephony.contacts.length === 0 ? telephony.fetchContacts() : Promise.resolve(),
  ]);
  refreshing.value = false;
}

onMounted(() => {
  fritz.startLiveThroughput();
  telephony.startCallMonitorListeners();
  refreshAll();
});

async function copyValue(key: string, value: string | null | undefined) {
  if (!value) return;
  try {
    await navigator.clipboard.writeText(value);
    copiedField.value = key;
    setTimeout(() => {
      if (copiedField.value === key) copiedField.value = null;
    }, 1800);
  } catch {
    // Clipboard unavailable
  }
}

const sparkline = computed(() => {
  const samples = fritz.throughputHistory;
  if (samples.length < 2) {
    return { downPath: "", upPath: "", maxLabel: "0 Mbit/s" };
  }
  const width = 420;
  const height = 92;
  const pad = 8;
  const usable = height - pad * 2;

  let maxBytes = 125_000;
  for (const s of samples) {
    if (s.downstreamBytesPerSec > maxBytes) maxBytes = s.downstreamBytesPerSec;
    if (s.upstreamBytesPerSec > maxBytes) maxBytes = s.upstreamBytesPerSec;
  }
  const ceiling = maxBytes * 1.15;

  const toPoints = (sel: (s: (typeof samples)[number]) => number) =>
    samples
      .map((s, idx) => {
        const x = (idx / (samples.length - 1)) * width;
        const y = pad + usable * (1 - sel(s) / ceiling);
        return `${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");

  return {
    downPath: toPoints((s) => s.downstreamBytesPerSec),
    upPath: toPoints((s) => s.upstreamBytesPerSec),
    maxLabel: formatByteRateAsMbit(ceiling),
  };
});

const totalSmartPowerWatts = computed(() => {
  let sum = 0;
  let hasPower = false;
  for (const dev of fritz.smartDevices) {
    if (dev.present && dev.powerWatts !== null) {
      sum += dev.powerWatts;
      hasPower = true;
    }
  }
  return hasPower ? sum : null;
});

const recentCalls = computed(() => telephony.calls.slice(0, 5));

function callTypeLabel(call: CallEntry): { label: string; cls: string } {
  switch (call.callType) {
    case "incoming":
      return { label: "Incoming", cls: "ok" };
    case "missed":
      return { label: "Missed", cls: "error" };
    case "outgoing":
      return { label: "Outgoing", cls: "neutral" };
    case "active_incoming":
      return { label: "Active (incoming)", cls: "warn" };
    case "active_outgoing":
      return { label: "Active (outgoing)", cls: "warn" };
    case "rejected":
      return { label: "Rejected", cls: "warn" };
    default:
      return { label: "Call", cls: "neutral" };
  }
}

function displayCallParty(call: CallEntry): string {
  const isOutgoing = call.callType === "outgoing" || call.callType === "active_outgoing";
  const number = isOutgoing ? call.called : call.caller;
  if (call.name) return call.name;
  const resolved = telephony.resolveContactName(number);
  return resolved || number || "Unknown";
}

function formatTemp(val: number | null): string {
  if (val === null) return "–";
  return `${val.toFixed(1)} °C`;
}

function formatWatts(val: number | null): string {
  if (val === null) return "–";
  return `${val.toFixed(1)} W`;
}
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Overview</h1>
        <p>Live status of internet, smart home, telephony, and your home network at a glance.</p>
      </div>
      <button type="button" :disabled="refreshing" @click="refreshAll">
        {{ refreshing ? "Refreshing..." : "Refresh all" }}
      </button>
    </header>

    <!-- Active Live Calls Banner -->
    <section
      v-if="telephony.activeCalls.length > 0"
      class="panel overview-live-calls"
      aria-label="Active calls"
    >
      <div class="panel-header">
        <h2>Active calls</h2>
        <span class="status-tag warn">{{ telephony.activeCalls.length }} active</span>
      </div>
      <div class="overview-list">
        <div
          v-for="call in telephony.activeCalls"
          :key="call.connectionId"
          class="overview-row"
        >
          <div>
            <strong>{{ telephony.resolveContactName(call.remoteNumber) || call.remoteNumber }}</strong>
            <span class="field-hint tabular" style="margin-left: 0.5rem">
              {{ call.remoteNumber }}
            </span>
          </div>
          <div class="overview-row-right">
            <span class="status-tag" :class="call.state === 'connected' ? 'ok' : 'warn'">
              {{ call.direction === "incoming" ? "Incoming" : "Outgoing" }} ·
              {{ call.state === "connected" ? "Connected" : "Ringing" }}
            </span>
          </div>
        </div>
      </div>
    </section>

    <!-- Top Summary KPIs -->
    <div class="metrics-row">
      <div class="metric-box">
        <div class="metric-label">Internet</div>
        <div class="metric-value">
          <span
            v-if="fritz.internet"
            class="status-tag"
            :class="fritz.internet.connected ? 'ok' : 'error'"
          >
            {{ fritz.internet.connected ? "Online" : fritz.internet.connectionStatus }}
          </span>
          <span v-else class="status-tag neutral">Loading...</span>
        </div>
        <div class="metric-sub tabular">
          {{ fritz.internet?.uptimeSeconds ? formatUptime(fritz.internet.uptimeSeconds) : "–" }}
        </div>
      </div>

      <div class="metric-box">
        <div class="metric-label">Current throughput</div>
        <div class="metric-value tabular">
          {{
            fritz.latestThroughput
              ? formatByteRateAsMbit(fritz.latestThroughput.downstreamBytesPerSec)
              : "–"
          }}
        </div>
        <div class="metric-sub tabular">
          Upload:
          {{
            fritz.latestThroughput
              ? formatByteRateAsMbit(fritz.latestThroughput.upstreamBytesPerSec)
              : "–"
          }}
        </div>
      </div>

      <div class="metric-box">
        <div class="metric-label">Home network</div>
        <div class="metric-value tabular">
          {{ fritz.hosts.length > 0 ? `${fritz.activeHostCount} active` : "–" }}
        </div>
        <div class="metric-sub tabular">
          {{ fritz.hosts.length }} known device{{ fritz.hosts.length === 1 ? "" : "s" }}
        </div>
      </div>

      <div class="metric-box">
        <div class="metric-label">System</div>
        <div class="metric-value tabular">
          {{ fritz.system ? fritz.system.deviceInfo.modelName : "–" }}
        </div>
        <div class="metric-sub">
          <span
            v-if="fritz.system?.updateInfo.upgradeAvailable"
            class="status-tag warn"
          >
            Update available
          </span>
          <span v-else class="tabular">
            FRITZ!OS {{ fritz.system?.deviceInfo.softwareVersion || "–" }}
          </span>
        </div>
      </div>
    </div>

    <!-- Main 2-Column Dashboard Grid -->
    <div class="overview-grid">
      <!-- Live Throughput & Today Volume -->
      <section class="panel" aria-labelledby="ov-throughput">
        <div class="panel-header">
          <h2 id="ov-throughput">Data throughput & usage</h2>
          <button type="button" class="small" @click="emit('navigate', 'internet')">
            Details
          </button>
        </div>

        <template v-if="fritz.latestThroughput">
          <div class="chart-header-meta">
            <div class="chart-legend" style="margin-bottom: 0">
              <span class="legend-item tabular">
                <span class="legend-swatch down" aria-hidden="true"></span>
                Download: {{ formatByteRateAsMbit(fritz.latestThroughput.downstreamBytesPerSec) }}
              </span>
              <span class="legend-item tabular">
                <span class="legend-swatch up" aria-hidden="true"></span>
                Upload: {{ formatByteRateAsMbit(fritz.latestThroughput.upstreamBytesPerSec) }}
              </span>
            </div>
            <span class="field-hint tabular">max. {{ sparkline.maxLabel }}</span>
          </div>

          <svg
            v-if="fritz.throughputHistory.length >= 2"
            class="throughput-svg overview-sparkline"
            viewBox="0 0 420 92"
            preserveAspectRatio="none"
            role="img"
            aria-label="Live throughput"
          >
            <polyline
              fill="none"
              stroke="var(--down-stroke)"
              stroke-width="2"
              :points="sparkline.downPath"
            />
            <polyline
              fill="none"
              stroke="var(--up-stroke)"
              stroke-width="2"
              :points="sparkline.upPath"
            />
          </svg>

          <dl class="overview-kv tabular">
            <div>
              <dt>Usage (24 hours)</dt>
              <dd v-if="fritz.volumeData && fritz.volumeData.points.length > 0">
                ↓ {{ formatTotalBytes(fritz.volumeData.totalDownBytes) }} /
                ↑ {{ formatTotalBytes(fritz.volumeData.totalUpBytes) }}
              </dd>
              <dd v-else>Collecting data...</dd>
            </div>
            <div>
              <dt>Since connection</dt>
              <dd>
                ↓ {{ formatTotalBytes(fritz.latestThroughput.totalBytesReceived) }} /
                ↑ {{ formatTotalBytes(fritz.latestThroughput.totalBytesSent) }}
              </dd>
            </div>
          </dl>
        </template>
        <p v-else class="empty-state">Waiting for live measurements...</p>
      </section>

      <!-- External Addresses & Line -->
      <section class="panel" aria-labelledby="ov-addresses">
        <div class="panel-header">
          <h2 id="ov-addresses">Addresses & line</h2>
          <button type="button" class="small" @click="emit('navigate', 'internet')">
            Internet
          </button>
        </div>

        <dl v-if="fritz.internet" class="overview-kv tabular">
          <div>
            <dt>External IPv4</dt>
            <dd class="overview-copy-val">
              <span>{{ fritz.internet.externalIp || "Not assigned" }}</span>
              <button
                v-if="fritz.internet.externalIp"
                type="button"
                class="copy-btn"
                @click="copyValue('ov-ipv4', fritz.internet.externalIp)"
              >
                {{ copiedField === "ov-ipv4" ? "Copied" : "Copy" }}
              </button>
            </dd>
          </div>
          <div>
            <dt>External IPv6</dt>
            <dd class="overview-copy-val">
              <span class="metric-value-mono">{{ fritz.internet.externalIpv6 || "Not assigned" }}</span>
              <button
                v-if="fritz.internet.externalIpv6"
                type="button"
                class="copy-btn"
                @click="copyValue('ov-ipv6', fritz.internet.externalIpv6)"
              >
                {{ copiedField === "ov-ipv6" ? "Copied" : "Copy" }}
              </button>
            </dd>
          </div>
          <div v-if="fritz.internet.ipv6Prefix">
            <dt>IPv6 prefix</dt>
            <dd class="metric-value-mono">{{ fritz.internet.ipv6Prefix }}</dd>
          </div>
          <div>
            <dt>Line capacity</dt>
            <dd>
              ↓ {{ formatBitRate(fritz.internet.maxDownstreamBps) }} /
              ↑ {{ formatBitRate(fritz.internet.maxUpstreamBps) }}
            </dd>
          </div>
        </dl>
        <p v-else class="empty-state">Loading connection settings...</p>
      </section>

      <!-- Smart Home Quick Controls -->
      <section class="panel" aria-labelledby="ov-smarthome">
        <div class="panel-header">
          <div>
            <h2 id="ov-smarthome">Smart Home</h2>
          </div>
          <div class="overview-header-actions">
            <span v-if="totalSmartPowerWatts !== null" class="status-tag neutral tabular">
              Total: {{ formatWatts(totalSmartPowerWatts) }}
            </span>
            <button type="button" class="small" @click="emit('navigate', 'smarthome')">
              All
            </button>
          </div>
        </div>

        <div v-if="fritz.smartError" class="notice error">{{ fritz.smartError }}</div>
        <p v-else-if="fritz.smartDevices.length === 0" class="empty-state">
          {{ fritz.smartLoading ? "Loading smart home devices..." : "No smart home devices found." }}
        </p>
        <div v-else class="overview-list">
          <div
            v-for="dev in fritz.smartDevices"
            :key="dev.ain"
            class="overview-row"
          >
            <div class="overview-row-main">
              <strong>{{ dev.name }}</strong>
              <span class="field-hint tabular">
                <template v-if="dev.temperatureCelsius !== null">
                  {{ formatTemp(dev.temperatureCelsius) }}
                </template>
                <template v-if="dev.temperatureCelsius !== null && dev.powerWatts !== null"> · </template>
                <template v-if="dev.powerWatts !== null">
                  {{ formatWatts(dev.powerWatts) }}
                </template>
                <template v-if="!dev.present"> · Offline</template>
              </span>
            </div>
            <div class="overview-row-right">
              <button
                v-if="dev.hasSwitch"
                type="button"
                class="small"
                :class="dev.switchOn ? 'primary' : ''"
                :disabled="!dev.present || dev.switchLocked || fritz.switchingAin === dev.ain"
                @click="fritz.toggleSmartSwitch(dev.ain, !dev.switchOn)"
              >
                {{ dev.switchOn ? "On" : "Off" }}
              </button>
              <span v-else class="status-tag" :class="dev.present ? 'ok' : 'neutral'">
                {{ dev.present ? "Active" : "Offline" }}
              </span>
            </div>
          </div>
        </div>
      </section>

      <!-- Telephony & Answering machine -->
      <section class="panel" aria-labelledby="ov-telephony">
        <div class="panel-header">
          <h2 id="ov-telephony">Telephony & voicemail</h2>
          <div class="overview-header-actions">
            <span
              v-if="telephony.unreadTamCount > 0"
              class="status-tag warn tabular"
            >
              {{ telephony.unreadTamCount }} unread voicemail
              message{{ telephony.unreadTamCount === 1 ? "" : "s" }}
            </span>
            <span
              class="status-tag"
              :class="telephony.callmonitorStatus.connected ? 'ok' : 'neutral'"
            >
              {{ telephony.callmonitorStatus.connected ? "Call monitoring active" : "Call monitoring inactive" }}
            </span>
            <button type="button" class="small" @click="emit('navigate', 'telephony')">
              Telephony
            </button>
          </div>
        </div>

        <div v-if="telephony.callsError" class="notice error">{{ telephony.callsError }}</div>
        <p v-else-if="recentCalls.length === 0" class="empty-state">
          {{ telephony.callsLoading ? "Loading call history..." : "No recent calls." }}
        </p>
        <div v-else class="overview-list">
          <div
            v-for="call in recentCalls"
            :key="call.id"
            class="overview-row"
          >
            <div class="overview-row-main">
              <strong>{{ displayCallParty(call) }}</strong>
              <span class="field-hint tabular">
                {{ call.date }}<template v-if="call.duration"> · {{ call.duration }}</template>
              </span>
            </div>
            <div class="overview-row-right">
              <span class="status-tag" :class="callTypeLabel(call).cls">
                {{ callTypeLabel(call).label }}
              </span>
            </div>
          </div>
        </div>
      </section>
    </div>
  </div>
</template>
