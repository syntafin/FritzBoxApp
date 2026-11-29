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

const rangeOptions: { value: HistoryRange; label: string }[] = [
  { value: "day", label: "Tag" },
  { value: "week", label: "Woche" },
  { value: "month", label: "Monat" },
  { value: "threeMonths", label: "3 Monate" },
  { value: "year", label: "Jahr" },
];

onMounted(() => {
  fritz.startLiveThroughput();
  if (!fritz.internet && !fritz.internetLoading) {
    fritz.fetchInternet();
  }
  fritz.fetchThroughputHistory();
});

function selectRange(range: HistoryRange) {
  selectedIndex.value = null;
  fritz.fetchThroughputHistory(range);
}

function formatAxisTime(tsSec: number, range: HistoryRange): string {
  const date = new Date(tsSec * 1000);
  if (range === "day") {
    return date.toLocaleTimeString("de-DE", { hour: "2-digit", minute: "2-digit" });
  }
  if (range === "week") {
    return date.toLocaleDateString("de-DE", {
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
    });
  }
  return date.toLocaleDateString("de-DE", {
    day: "2-digit",
    month: "2-digit",
    year: range === "year" ? "2-digit" : undefined,
  });
}

function formatFullTimestamp(tsSec: number): string {
  return new Date(tsSec * 1000).toLocaleString("de-DE", {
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
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Internet & Datendurchsatz</h1>
        <p>Verbindungsstatus, Live-Auslastung und lokal gespeicherte Verlaufsstatistiken.</p>
      </div>
      <button type="button" :disabled="fritz.internetLoading" @click="fritz.fetchInternet">
        {{ fritz.internetLoading ? "Aktualisiert..." : "Status aktualisieren" }}
      </button>
    </header>

    <div v-if="fritz.internetError" class="notice error" role="alert">
      <div>Internetstatus konnte nicht abgerufen werden: {{ fritz.internetError }}</div>
      <div class="notice-actions">
        <button type="button" class="small" @click="emit('open-connection')">
          Verbindung prüfen
        </button>
      </div>
    </div>

    <p v-if="fritz.internetLoading && !fritz.internet" class="empty-state" role="status">
      Verbindungsstatus wird von der FRITZ!Box geladen...
    </p>

    <template v-if="fritz.internet">
      <div class="metrics-row">
        <div class="metric-box">
          <div class="metric-label">Status</div>
          <div class="metric-value">
            <span class="status-tag" :class="fritz.internet.connected ? 'ok' : 'error'">
              {{ fritz.internet.connected ? "Online" : fritz.internet.connectionStatus }}
            </span>
          </div>
          <div class="metric-sub">
            {{ fritz.internet.accessType || fritz.internet.connectionType }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Externe IPv4</div>
          <div class="metric-value tabular">
            {{ fritz.internet.externalIp || "Nicht zugewiesen" }}
          </div>
          <div class="metric-sub tabular">
            Laufzeit: {{ formatUptime(fritz.internet.uptimeSeconds) }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Leitungskapazität</div>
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
        <h2 id="throughput-heading">Aktueller Datendurchsatz (letzte 2 Minuten)</h2>
        <span v-if="fritz.latestThroughput" class="status-tag neutral tabular">
          Skala max. {{ liveChart.maxLabel }}
        </span>
      </div>

      <div v-if="fritz.throughputError && !fritz.latestThroughput" class="notice error" role="alert">
        Live-Durchsatz konnte nicht geladen werden: {{ fritz.throughputError }}
      </div>

      <template v-else-if="fritz.latestThroughput">
        <div class="metrics-row">
          <div class="metric-box">
            <div class="metric-label">Download aktuell</div>
            <div class="metric-value tabular">
              {{ formatByteRateAsMbit(fritz.latestThroughput.downstreamBytesPerSec) }}
            </div>
            <div class="metric-sub tabular">
              {{ formatByteRate(fritz.latestThroughput.downstreamBytesPerSec) }}
            </div>
          </div>

          <div class="metric-box">
            <div class="metric-label">Upload aktuell</div>
            <div class="metric-value tabular">
              {{ formatByteRateAsMbit(fritz.latestThroughput.upstreamBytesPerSec) }}
            </div>
            <div class="metric-sub tabular">
              {{ formatByteRate(fritz.latestThroughput.upstreamBytesPerSec) }}
            </div>
          </div>

          <div class="metric-box">
            <div class="metric-label">Gesamtvolumen (Sitzung)</div>
            <div class="metric-value tabular">
              {{ formatTotalBytes(fritz.latestThroughput.totalBytesReceived) }}
            </div>
            <div class="metric-sub tabular">
              Gesendet: {{ formatTotalBytes(fritz.latestThroughput.totalBytesSent) }}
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
          aria-label="Live-Verlauf von Download- und Upload-Durchsatz"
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
          Erster Messwert erfasst. Verlauf erscheint nach dem nächsten Messintervall...
        </p>
      </template>

      <p v-else class="empty-state" role="status">
        Warte auf ersten Durchsatz-Messwert von der FRITZ!Box...
      </p>
    </section>

    <section class="panel" aria-labelledby="history-heading">
      <div class="panel-header">
        <h2 id="history-heading">Durchsatz-Statistik</h2>
        <div class="segment-group" role="group" aria-label="Zeitraum wählen">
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
        Statistik wird aus der lokalen Datenbank geladen...
      </p>

      <p
        v-else-if="!fritz.historyData || fritz.historyData.points.length === 0"
        class="empty-state"
      >
        Noch keine gespeicherten Messwerte für diesen Zeitraum. Die App protokolliert den Durchsatz
        automatisch im Hintergrund (auch im System-Tray).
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
            <div class="metric-label">Erfasste Messpunkte</div>
            <div class="metric-value tabular">
              {{ fritz.historyData.totalSamples.toLocaleString("de-DE") }}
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
            Skala: 0 bis {{ historyChart.maxLabel }} (Mitte: {{ historyChart.midLabel }})
          </span>
        </div>

        <svg
          class="throughput-svg history-svg"
          viewBox="0 0 640 180"
          preserveAspectRatio="none"
          role="img"
          aria-label="Historischer Durchsatz-Verlauf"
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
  </div>
</template>
