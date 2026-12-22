<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useFritzStore, type HistoryRange } from "../stores/fritz";
import {
  formatBitRate,
  formatByteRate,
  formatByteRateAsMbit,
  formatTotalBytes,
  formatUptime,
} from "../utils/format";

const emit = defineEmits<{
  (e: "open-connection"): void;
}>();

const fritz = useFritzStore();
const selectedIndex = ref<number | null>(null);
const selectedVolumeIndex = ref<number | null>(null);
const copiedField = ref<string | null>(null);
const confirmReconnect = ref(false);

const rangeOptions: { value: HistoryRange; label: string }[] = [
  { value: "day", label: "Day" },
  { value: "week", label: "Week" },
  { value: "month", label: "Month" },
  { value: "threeMonths", label: "3 months" },
  { value: "year", label: "Year" },
];

onMounted(() => {
  fritz.startLiveThroughput();
  if (!fritz.internet && !fritz.internetLoading) {
    fritz.fetchInternet();
  }
  fritz.fetchThroughputHistory();
  fritz.fetchVolumeHistory();
  fritz.fetchDslInfo();
});

async function copyValue(key: string, value: string | null | undefined) {
  if (!value) return;
  try {
    await navigator.clipboard.writeText(value);
    copiedField.value = key;
    setTimeout(() => {
      if (copiedField.value === key) {
        copiedField.value = null;
      }
    }, 1800);
  } catch {
    // Clipboard unavailable
  }
}

function selectRange(range: HistoryRange) {
  selectedIndex.value = null;
  fritz.fetchThroughputHistory(range);
}

function selectVolumeRange(range: HistoryRange) {
  selectedVolumeIndex.value = null;
  fritz.fetchVolumeHistory(range);
}

function formatAxisTime(tsSec: number, range: HistoryRange): string {
  const date = new Date(tsSec * 1000);
  if (range === "day") {
    return date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  }
  if (range === "week") {
    return date.toLocaleDateString("en-GB", {
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
    });
  }
  return date.toLocaleDateString("en-GB", {
    day: "2-digit",
    month: "2-digit",
    year: range === "year" ? "2-digit" : undefined,
  });
}

function formatFullTimestamp(tsSec: number): string {
  return new Date(tsSec * 1000).toLocaleString("en-GB", {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

const liveChart = computed(() => {
  const samples = fritz.throughputHistory;
  if (samples.length < 2) {
    return { downPath: "", upPath: "", maxLabel: "0 Mbit/s" };
  }

  const width = 600;
  const height = 150;
  const padTop = 12;
  const padBottom = 10;
  const usableHeight = height - padTop - padBottom;

  let maxBytes = 125_000;
  for (const s of samples) {
    if (s.downstreamBytesPerSec > maxBytes) maxBytes = s.downstreamBytesPerSec;
    if (s.upstreamBytesPerSec > maxBytes) maxBytes = s.upstreamBytesPerSec;
  }
  const ceiling = maxBytes * 1.15;

  const toCoords = (selector: (s: (typeof samples)[number]) => number) =>
    samples
      .map((s, idx) => {
        const x = (idx / (samples.length - 1)) * width;
        const y = padTop + usableHeight * (1 - selector(s) / ceiling);
        return `${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");

  return {
    downPath: toCoords((s) => s.downstreamBytesPerSec),
    upPath: toCoords((s) => s.upstreamBytesPerSec),
    maxLabel: formatByteRateAsMbit(ceiling),
  };
});

const historyChart = computed(() => {
  const data = fritz.historyData;
  if (!data || data.points.length === 0) {
    return {
      downPath: "",
      upPath: "",
      dots: [] as { x: number; yDown: number; yUp: number; index: number }[],
      maxLabel: "0 Mbit/s",
      midLabel: "0 Mbit/s",
      startLabel: "",
      midTimeLabel: "",
      endLabel: "",
    };
  }

  const pts = data.points;
  const width = 640;
  const height = 180;
  const padTop = 14;
  const padBottom = 14;
  const usableHeight = height - padTop - padBottom;

  let maxBytes = 125_000;
  for (const p of pts) {
    if (p.downAvgBps > maxBytes) maxBytes = p.downAvgBps;
    if (p.upAvgBps > maxBytes) maxBytes = p.upAvgBps;
  }
  const ceiling = maxBytes * 1.15;

  const dots = pts.map((p, idx) => {
    const x = pts.length === 1 ? width / 2 : (idx / (pts.length - 1)) * width;
    const yDown = padTop + usableHeight * (1 - p.downAvgBps / ceiling);
    const yUp = padTop + usableHeight * (1 - p.upAvgBps / ceiling);
    return { x, yDown, yUp, index: idx };
  });

  const downPath = dots.map((d) => `${d.x.toFixed(1)},${d.yDown.toFixed(1)}`).join(" ");
  const upPath = dots.map((d) => `${d.x.toFixed(1)},${d.yUp.toFixed(1)}`).join(" ");

  const first = pts[0];
  const mid = pts[Math.floor(pts.length / 2)];
  const last = pts[pts.length - 1];

  return {
    downPath,
    upPath,
    dots,
    maxLabel: formatByteRateAsMbit(ceiling),
    midLabel: formatByteRateAsMbit(ceiling / 2),
    startLabel: formatAxisTime(first.timestampSec, data.range),
    midTimeLabel: pts.length > 2 ? formatAxisTime(mid.timestampSec, data.range) : "",
    endLabel: pts.length > 1 ? formatAxisTime(last.timestampSec, data.range) : "",
  };
});

const inspectedPoint = computed(() => {
  const data = fritz.historyData;
  if (!data || selectedIndex.value === null) return null;
  return data.points[selectedIndex.value] ?? null;
});

const volumeChart = computed(() => {
  const data = fritz.volumeData;
  if (!data || data.points.length === 0) {
    return {
      bars: [] as {
        index: number;
        xDown: number;
        yDown: number;
        hDown: number;
        xUp: number;
        yUp: number;
        hUp: number;
        barWidth: number;
      }[],
      maxLabel: "0 MB",
      midLabel: "0 MB",
      startLabel: "",
      midTimeLabel: "",
      endLabel: "",
    };
  }

  const pts = data.points;
  const width = 640;
  const height = 180;
  const padTop = 14;
  const padBottom = 10;
  const usableHeight = height - padTop - padBottom;

  let maxBytes = 1_000_000;
  for (const p of pts) {
    if (p.downBytes > maxBytes) maxBytes = p.downBytes;
    if (p.upBytes > maxBytes) maxBytes = p.upBytes;
  }
  const ceiling = maxBytes * 1.15;

  const slotWidth = width / pts.length;
  const gap = Math.min(6, slotWidth * 0.18);
  const barWidth = Math.max(3, Math.min(20, (slotWidth - gap * 2) / 2));

  const bars = pts.map((p, idx) => {
    const groupWidth = barWidth * 2 + 2;
    const xStart = idx * slotWidth + (slotWidth - groupWidth) / 2;
    const hDown = Math.max(p.downBytes > 0 ? 2 : 0, (p.downBytes / ceiling) * usableHeight);
    const hUp = Math.max(p.upBytes > 0 ? 2 : 0, (p.upBytes / ceiling) * usableHeight);
    const baseY = height - padBottom;
    return {
      index: idx,
      xDown: xStart,
      yDown: baseY - hDown,
      hDown,
      xUp: xStart + barWidth + 2,
      yUp: baseY - hUp,
      hUp,
      barWidth,
    };
  });

  const first = pts[0];
  const mid = pts[Math.floor(pts.length / 2)];
  const last = pts[pts.length - 1];

  return {
    bars,
    maxLabel: formatTotalBytes(ceiling),
    midLabel: formatTotalBytes(ceiling / 2),
    startLabel: formatAxisTime(first.timestampSec, data.range),
    midTimeLabel: pts.length > 2 ? formatAxisTime(mid.timestampSec, data.range) : "",
    endLabel: pts.length > 1 ? formatAxisTime(last.timestampSec, data.range) : "",
  };
});

const inspectedVolumePoint = computed(() => {
  const data = fritz.volumeData;
  if (!data || selectedVolumeIndex.value === null) return null;
  return data.points[selectedVolumeIndex.value] ?? null;
});
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Internet & throughput</h1>
        <p>Connection status, live usage, and locally stored history.</p>
      </div>
      <div class="actions">
        <template v-if="confirmReconnect">
          <button
            type="button"
            class="primary"
            :disabled="fritz.reconnectBusy"
            @click="
              confirmReconnect = false;
              fritz.reconnectInternet();
            "
          >
            {{ fritz.reconnectBusy ? "Reconnecting..." : "Reconnect now" }}
          </button>
          <button type="button" @click="confirmReconnect = false">Cancel</button>
        </template>
        <button
          v-else
          type="button"
          :disabled="fritz.reconnectBusy"
          @click="confirmReconnect = true"
        >
          Request new IP (reconnect)
        </button>
        <button type="button" :disabled="fritz.internetLoading" @click="fritz.fetchInternet">
          {{ fritz.internetLoading ? "Refreshing..." : "Refresh status" }}
        </button>
      </div>
    </header>

    <div
      v-if="fritz.reconnectMessage"
      class="notice"
      :class="fritz.reconnectMessage.ok ? 'ok' : 'error'"
      role="status"
    >
      {{ fritz.reconnectMessage.text }}
    </div>

    <div v-if="fritz.internetError" class="notice error" role="alert">
      <div>Could not retrieve internet status: {{ fritz.internetError }}</div>
      <div class="notice-actions">
        <button type="button" class="small" @click="emit('open-connection')">
          Check connection
        </button>
      </div>
    </div>

    <p v-if="fritz.internetLoading && !fritz.internet" class="empty-state" role="status">
      Loading connection status from FRITZ!Box...
    </p>

    <template v-if="fritz.internet">
      <div class="metrics-row metrics-row-internet">
        <div class="metric-box">
          <div class="metric-label">Status</div>
          <div class="metric-value">
            <span class="status-tag" :class="fritz.internet.connected ? 'ok' : 'error'">
              {{ fritz.internet.connected ? "Online" : fritz.internet.connectionStatus }}
            </span>
          </div>
          <div class="metric-sub tabular">
            {{ fritz.internet.accessType || fritz.internet.connectionType }} · Uptime:
            {{ formatUptime(fritz.internet.uptimeSeconds) }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label-row">
            <span class="metric-label">External IPv4</span>
            <button
              v-if="fritz.internet.externalIp"
              type="button"
              class="copy-btn"
              @click="copyValue('ipv4', fritz.internet.externalIp)"
            >
              {{ copiedField === "ipv4" ? "Copied" : "Copy" }}
            </button>
          </div>
          <div class="metric-value tabular">
            {{ fritz.internet.externalIp || "Not assigned" }}
          </div>
          <div class="metric-sub">
            {{ fritz.internet.connectionType }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label-row">
            <span class="metric-label">External IPv6</span>
            <button
              v-if="fritz.internet.externalIpv6"
              type="button"
              class="copy-btn"
              @click="copyValue('ipv6', fritz.internet.externalIpv6)"
            >
              {{ copiedField === "ipv6" ? "Copied" : "Copy" }}
            </button>
          </div>
          <div class="metric-value metric-value-mono tabular">
            {{ fritz.internet.externalIpv6 || "Not assigned" }}
          </div>
          <div v-if="fritz.internet.ipv6Prefix" class="metric-sub metric-sub-row tabular">
            <span>Prefix: {{ fritz.internet.ipv6Prefix }}</span>
            <button
              type="button"
              class="copy-btn"
              @click="copyValue('prefix', fritz.internet.ipv6Prefix)"
            >
              {{ copiedField === "prefix" ? "Copied" : "Copy" }}
            </button>
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Line capacity</div>
          <div class="metric-value tabular">
            {{ formatBitRate(fritz.internet.maxDownstreamBps) }}
          </div>
          <div class="metric-sub tabular">
            Upload: {{ formatBitRate(fritz.internet.maxUpstreamBps) }}
          </div>
        </div>
      </div>
    </template>

    <section class="panel" aria-labelledby="throughput-heading">
      <div class="panel-header">
        <h2 id="throughput-heading">Current throughput (last 2 minutes)</h2>
        <span v-if="fritz.latestThroughput" class="status-tag neutral tabular">
          Skala max. {{ liveChart.maxLabel }}
        </span>
      </div>

      <div v-if="fritz.throughputError && !fritz.latestThroughput" class="notice error" role="alert">
        Could not load live throughput: {{ fritz.throughputError }}
      </div>

      <template v-else-if="fritz.latestThroughput">
        <div class="metrics-row">
          <div class="metric-box">
            <div class="metric-label">Download rate</div>
            <div class="metric-value tabular">
              {{ formatByteRateAsMbit(fritz.latestThroughput.downstreamBytesPerSec) }}
            </div>
            <div class="metric-sub tabular">
              {{ formatByteRate(fritz.latestThroughput.downstreamBytesPerSec) }}
            </div>
          </div>

          <div class="metric-box">
            <div class="metric-label">Upload rate</div>
            <div class="metric-value tabular">
              {{ formatByteRateAsMbit(fritz.latestThroughput.upstreamBytesPerSec) }}
            </div>
            <div class="metric-sub tabular">
              {{ formatByteRate(fritz.latestThroughput.upstreamBytesPerSec) }}
            </div>
          </div>

          <div class="metric-box">
            <div class="metric-label">Total usage (since connection)</div>
            <div class="metric-value tabular">
              {{ formatTotalBytes(fritz.latestThroughput.totalBytesReceived) }}
            </div>
            <div class="metric-sub tabular">
              Sent: {{ formatTotalBytes(fritz.latestThroughput.totalBytesSent) }}
            </div>
          </div>
        </div>

        <div class="chart-legend">
          <span class="legend-item">
            <span class="legend-swatch down" aria-hidden="true"></span>
            Download
          </span>
          <span class="legend-item">
            <span class="legend-swatch up" aria-hidden="true"></span>
            Upload
          </span>
        </div>

        <svg
          v-if="fritz.throughputHistory.length >= 2"
          class="throughput-svg"
          viewBox="0 0 600 150"
          preserveAspectRatio="none"
          role="img"
          aria-label="Live download and upload throughput history"
        >
          <polyline
            fill="none"
            stroke="var(--down-stroke)"
            stroke-width="2"
            :points="liveChart.downPath"
          />
          <polyline
            fill="none"
            stroke="var(--up-stroke)"
            stroke-width="2"
            :points="liveChart.upPath"
          />
        </svg>

        <p v-else class="empty-state" role="status">
          First measurement recorded. History will appear after the next interval...
        </p>
      </template>

      <p v-else class="empty-state" role="status">
        Waiting for the first throughput measurement from the FRITZ!Box...
      </p>
    </section>

    <section class="panel" aria-labelledby="history-heading">
      <div class="panel-header">
        <h2 id="history-heading">Throughput history</h2>
        <div class="segment-group" role="group" aria-label="Choose time range">
          <button
            v-for="opt in rangeOptions"
            :key="opt.value"
            type="button"
            class="segment-btn"
            :class="{ active: fritz.historyRange === opt.value }"
            :aria-pressed="fritz.historyRange === opt.value"
            @click="selectRange(opt.value)"
          >
            {{ opt.label }}
          </button>
        </div>
      </div>

      <div v-if="fritz.historyError" class="notice error" role="alert">
        {{ fritz.historyError }}
      </div>

      <p v-else-if="fritz.historyLoading && !fritz.historyData" class="empty-state" role="status">
        Loading statistics from the local database...
      </p>

      <p
        v-else-if="!fritz.historyData || fritz.historyData.points.length === 0"
        class="empty-state"
      >
        No saved measurements for this period yet. The app records throughput
        automatically in the background, including in the system tray.
      </p>

      <template v-else>
        <div class="metrics-row">
          <div class="metric-box">
            <div class="metric-label">Download (Ø / Spitze)</div>
            <div class="metric-value tabular">
              {{ formatByteRateAsMbit(fritz.historyData.avgDownBps) }}
            </div>
            <div class="metric-sub tabular">
              Spitze: {{ formatByteRateAsMbit(fritz.historyData.peakDownBps) }}
            </div>
          </div>

          <div class="metric-box">
            <div class="metric-label">Upload (Ø / Spitze)</div>
            <div class="metric-value tabular">
              {{ formatByteRateAsMbit(fritz.historyData.avgUpBps) }}
            </div>
            <div class="metric-sub tabular">
              Spitze: {{ formatByteRateAsMbit(fritz.historyData.peakUpBps) }}
            </div>
          </div>

          <div class="metric-box">
            <div class="metric-label">Recorded data points</div>
            <div class="metric-value tabular">
              {{ fritz.historyData.totalSamples.toLocaleString("en-GB") }}
            </div>
            <div class="metric-sub tabular">
              {{ fritz.historyData.points.length }} Zeitabschnitte
            </div>
          </div>
        </div>

        <div class="chart-header-meta">
          <div class="chart-legend" style="margin-bottom: 0">
            <span class="legend-item">
              <span class="legend-swatch down" aria-hidden="true"></span>
              Download (Ø)
            </span>
            <span class="legend-item">
              <span class="legend-swatch up" aria-hidden="true"></span>
              Upload (Ø)
            </span>
          </div>
          <span class="field-hint tabular">
            Scale: 0 to {{ historyChart.maxLabel }} (midpoint: {{ historyChart.midLabel }})
          </span>
        </div>

        <svg
          class="throughput-svg history-svg"
          viewBox="0 0 640 180"
          preserveAspectRatio="none"
          role="img"
          aria-label="Throughput history"
          @mouseleave="selectedIndex = null"
        >
          <line x1="0" y1="90" x2="640" y2="90" stroke="var(--border)" stroke-dasharray="4 4" />
          <polyline
            v-if="historyChart.dots.length >= 2"
            fill="none"
            stroke="var(--down-stroke)"
            stroke-width="2"
            :points="historyChart.downPath"
          />
          <polyline
            v-if="historyChart.dots.length >= 2"
            fill="none"
            stroke="var(--up-stroke)"
            stroke-width="2"
            :points="historyChart.upPath"
          />
          <g v-for="dot in historyChart.dots" :key="dot.index">
            <circle
              :cx="dot.x"
              :cy="dot.yDown"
              :r="selectedIndex === dot.index ? 5 : 3"
              fill="var(--down-stroke)"
              @mouseenter="selectedIndex = dot.index"
            />
            <circle
              :cx="dot.x"
              :cy="dot.yUp"
              :r="selectedIndex === dot.index ? 5 : 3"
              fill="var(--up-stroke)"
              @mouseenter="selectedIndex = dot.index"
            />
          </g>
        </svg>

        <div class="axis-labels tabular">
          <span>{{ historyChart.startLabel }}</span>
          <span>{{ historyChart.midTimeLabel }}</span>
          <span>{{ historyChart.endLabel }}</span>
        </div>

        <p v-if="inspectedPoint" class="inspect-bar tabular">
          <strong>{{ formatFullTimestamp(inspectedPoint.timestampSec) }}</strong>
          <span>Download Ø {{ formatByteRateAsMbit(inspectedPoint.downAvgBps) }} (Spitze {{ formatByteRateAsMbit(inspectedPoint.downMaxBps) }})</span>
          <span>Upload Ø {{ formatByteRateAsMbit(inspectedPoint.upAvgBps) }} (Spitze {{ formatByteRateAsMbit(inspectedPoint.upMaxBps) }})</span>
        </p>
      </template>
    </section>

    <section class="panel" aria-labelledby="volume-heading">
      <div class="panel-header">
        <h2 id="volume-heading">Data usage statistics</h2>
        <div class="segment-group" role="group" aria-label="Choose usage period">
          <button
            v-for="opt in rangeOptions"
            :key="opt.value"
            type="button"
            class="segment-btn"
            :class="{ active: fritz.volumeRange === opt.value }"
            :aria-pressed="fritz.volumeRange === opt.value"
            @click="selectVolumeRange(opt.value)"
          >
            {{ opt.label }}
          </button>
        </div>
      </div>

      <div v-if="fritz.volumeError" class="notice error" role="alert">
        {{ fritz.volumeError }}
      </div>

      <p v-else-if="fritz.volumeLoading && !fritz.volumeData" class="empty-state" role="status">
        Loading usage statistics...
      </p>

      <p
        v-else-if="!fritz.volumeData || fritz.volumeData.points.length === 0"
        class="empty-state"
      >
        No usage changes have been recorded for this period. Once the app is running, data volume
        from the FRITZ!Box 64-bit counters is recorded hourly.
      </p>

      <template v-else>
        <div class="metrics-row">
          <div class="metric-box">
            <div class="metric-label">Download (period)</div>
            <div class="metric-value tabular">
              {{ formatTotalBytes(fritz.volumeData.totalDownBytes) }}
            </div>
          </div>
          <div class="metric-box">
            <div class="metric-label">Upload (period)</div>
            <div class="metric-value tabular">
              {{ formatTotalBytes(fritz.volumeData.totalUpBytes) }}
            </div>
          </div>
          <div class="metric-box">
            <div class="metric-label">Total (period)</div>
            <div class="metric-value tabular">
              {{ formatTotalBytes(fritz.volumeData.totalDownBytes + fritz.volumeData.totalUpBytes) }}
            </div>
          </div>
        </div>

        <div class="chart-header-meta">
          <div class="chart-legend" style="margin-bottom: 0">
            <span class="legend-item">
              <span class="legend-swatch down" aria-hidden="true"></span>
              Download
            </span>
            <span class="legend-item">
              <span class="legend-swatch up" aria-hidden="true"></span>
              Upload
            </span>
          </div>
          <span class="field-hint tabular">
            Scale: 0 to {{ volumeChart.maxLabel }} (midpoint: {{ volumeChart.midLabel }})
          </span>
        </div>

        <svg
          class="throughput-svg history-svg"
          viewBox="0 0 640 180"
          preserveAspectRatio="none"
          role="img"
          aria-label="Historical data usage by period"
          @mouseleave="selectedVolumeIndex = null"
        >
          <line x1="0" y1="90" x2="640" y2="90" stroke="var(--border)" stroke-dasharray="4 4" />
          <g
            v-for="bar in volumeChart.bars"
            :key="bar.index"
            @mouseenter="selectedVolumeIndex = bar.index"
          >
            <rect
              :x="bar.xDown"
              :y="bar.yDown"
              :width="bar.barWidth"
              :height="bar.hDown"
              fill="var(--down-stroke)"
              :opacity="selectedVolumeIndex === null || selectedVolumeIndex === bar.index ? 0.9 : 0.4"
              rx="1.5"
            />
            <rect
              :x="bar.xUp"
              :y="bar.yUp"
              :width="bar.barWidth"
              :height="bar.hUp"
              fill="var(--up-stroke)"
              :opacity="selectedVolumeIndex === null || selectedVolumeIndex === bar.index ? 0.9 : 0.4"
              rx="1.5"
            />
          </g>
        </svg>

        <div class="axis-labels tabular">
          <span>{{ volumeChart.startLabel }}</span>
          <span>{{ volumeChart.midTimeLabel }}</span>
          <span>{{ volumeChart.endLabel }}</span>
        </div>

        <p v-if="inspectedVolumePoint" class="inspect-bar tabular">
          <strong>{{ formatFullTimestamp(inspectedVolumePoint.timestampSec) }}</strong>
          <span>Download: {{ formatTotalBytes(inspectedVolumePoint.downBytes) }}</span>
          <span>Upload: {{ formatTotalBytes(inspectedVolumePoint.upBytes) }}</span>
          <span>Total: {{ formatTotalBytes(inspectedVolumePoint.downBytes + inspectedVolumePoint.upBytes) }}</span>
        </p>
      </template>
    </section>

    <section v-if="fritz.dslInfo" class="panel" aria-labelledby="dsl-heading">
      <div class="panel-header">
        <h2 id="dsl-heading">Leitungsdiagnose (DSL)</h2>
        <span class="status-tag" :class="fritz.dslInfo.status === 'Up' ? 'ok' : 'warn'">
          {{ fritz.dslInfo.status }}
        </span>
      </div>

      <div class="metrics-row" style="margin-bottom: 0">
        <div class="metric-box">
          <div class="metric-label">Current sync rate</div>
          <div class="metric-value tabular">
            {{ formatBitRate(fritz.dslInfo.downstreamCurrKbps * 1000) }}
          </div>
          <div class="metric-sub tabular">
            Upload: {{ formatBitRate(fritz.dslInfo.upstreamCurrKbps * 1000) }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Signal-to-noise margin (SNR)</div>
          <div class="metric-value tabular">
            {{
              fritz.dslInfo.downstreamSnrDb !== null
                ? `${fritz.dslInfo.downstreamSnrDb.toFixed(1)} dB`
                : "–"
            }}
          </div>
          <div class="metric-sub tabular">
            Upload:
            {{
              fritz.dslInfo.upstreamSnrDb !== null
                ? `${fritz.dslInfo.upstreamSnrDb.toFixed(1)} dB`
                : "–"
            }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Line attenuation</div>
          <div class="metric-value tabular">
            {{
              fritz.dslInfo.downstreamAttenuationDb !== null
                ? `${fritz.dslInfo.downstreamAttenuationDb.toFixed(1)} dB`
                : "–"
            }}
          </div>
          <div class="metric-sub tabular">
            Upload:
            {{
              fritz.dslInfo.upstreamAttenuationDb !== null
                ? `${fritz.dslInfo.upstreamAttenuationDb.toFixed(1)} dB`
                : "–"
            }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Total line errors</div>
          <div class="metric-value tabular">
            {{ (fritz.dslInfo.crcErrors ?? 0).toLocaleString("en-GB") }} CRC
          </div>
          <div class="metric-sub tabular">
            FEC: {{ (fritz.dslInfo.fecErrors ?? 0).toLocaleString("en-GB") }}
          </div>
        </div>
      </div>
    </section>
  </div>
</template>
