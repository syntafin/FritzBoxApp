<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useAppMonitorStore } from "../stores/appMonitor";
import { useConnectionStore } from "../stores/connection";
import type { HistoryRange } from "../stores/fritz";
import { formatByteRate, formatTotalBytes } from "../utils/format";

type TabKey = "usage" | "changes" | "apps";
type SortKey = "total" | "down" | "up" | "live" | "connections" | "name";

const monitor = useAppMonitorStore();
const connection = useConnectionStore();

const activeTab = ref<TabKey>("usage");
const searchQuery = ref("");
const sortBy = ref<SortKey>("total");
const showUnreadOnly = ref(false);
const expandedKey = ref<string | null>(null);
const copiedKey = ref<string | null>(null);

const rangeOptions: { value: HistoryRange; label: string }[] = [
  { value: "day", label: "Day" },
  { value: "week", label: "Week" },
  { value: "month", label: "Month" },
  { value: "threeMonths", label: "3 months" },
  { value: "year", label: "Year" },
];

onMounted(async () => {
  await monitor.startListeners();
  await Promise.allSettled([
    monitor.fetchUsage(),
    monitor.fetchChangeEvents(),
    monitor.fetchFingerprints(),
  ]);
});

async function refreshCurrent() {
  await Promise.allSettled([
    monitor.fetchSnapshot(),
    monitor.fetchUsage(),
    monitor.fetchChangeEvents(),
    monitor.fetchFingerprints(),
  ]);
}

function selectRange(range: HistoryRange) {
  monitor.fetchUsage(range);
}

function toggleExpand(exeKey: string) {
  expandedKey.value = expandedKey.value === exeKey ? null : exeKey;
}

async function copyText(key: string, value: string) {
  if (!value) return;
  try {
    await navigator.clipboard.writeText(value);
    copiedKey.value = key;
    setTimeout(() => {
      if (copiedKey.value === key) copiedKey.value = null;
    }, 1800);
  } catch {
    // Clipboard unavailable
  }
}

function formatDateTime(tsSec: number): string {
  if (!tsSec) return "–";
  return new Date(tsSec * 1000).toLocaleString("en-GB", {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function shortHash(hash: string | null | undefined): string {
  if (!hash) return "–";
  return hash.length > 14 ? `${hash.slice(0, 14)}...` : hash;
}

function changeKindMeta(kind: string): { label: string; cls: string } {
  switch (kind) {
    case "version_changed":
      return { label: "Version changed", cls: "warn" };
    case "binary_changed":
      return { label: "File changed", cls: "error" };
    default:
      return { label: "Metadata changed", cls: "neutral" };
  }
}

interface CombinedAppRow {
  exeKey: string;
  exePath: string;
  appName: string;
  companyName: string | null;
  fileVersion: string | null;
  productVersion: string | null;
  downBytes: number;
  upBytes: number;
  totalBytes: number;
  liveDownBps: number;
  liveUpBps: number;
  activeConnections: number;
  lastSeenTs: number;
}

const combinedApps = computed<CombinedAppRow[]>(() => {
  const map = new Map<string, CombinedAppRow>();

  if (monitor.usageData) {
    for (const app of monitor.usageData.apps) {
      map.set(app.exeKey, {
        exeKey: app.exeKey,
        exePath: app.exePath,
        appName: app.appName,
        companyName: app.companyName,
        fileVersion: app.fileVersion,
        productVersion: app.productVersion,
        downBytes: app.downBytes,
        upBytes: app.upBytes,
        totalBytes: app.totalBytes,
        liveDownBps: 0,
        liveUpBps: 0,
        activeConnections: 0,
        lastSeenTs: app.lastSeenTs,
      });
    }
  }

  if (monitor.snapshot) {
    for (const live of monitor.snapshot.liveApps) {
      const existing = map.get(live.exeKey);
      if (existing) {
        existing.liveDownBps = live.downBytesPerSec;
        existing.liveUpBps = live.upBytesPerSec;
        existing.activeConnections = live.activeConnections;
        if (live.fileVersion) existing.fileVersion = live.fileVersion;
        if (live.productVersion) existing.productVersion = live.productVersion;
        if (live.companyName) existing.companyName = live.companyName;
        existing.lastSeenTs = Math.max(existing.lastSeenTs, monitor.snapshot.timestampSec);
      } else {
        map.set(live.exeKey, {
          exeKey: live.exeKey,
          exePath: live.exePath,
          appName: live.appName,
          companyName: live.companyName,
          fileVersion: live.fileVersion,
          productVersion: live.productVersion,
          downBytes: 0,
          upBytes: 0,
          totalBytes: 0,
          liveDownBps: live.downBytesPerSec,
          liveUpBps: live.upBytesPerSec,
          activeConnections: live.activeConnections,
          lastSeenTs: monitor.snapshot.timestampSec,
        });
      }
    }
  }

  const q = searchQuery.value.trim().toLowerCase();
  let rows = Array.from(map.values());
  if (q) {
    rows = rows.filter(
      (r) =>
        r.appName.toLowerCase().includes(q) ||
        r.exePath.toLowerCase().includes(q) ||
        (r.companyName && r.companyName.toLowerCase().includes(q)) ||
        (r.fileVersion && r.fileVersion.toLowerCase().includes(q))
    );
  }

  rows.sort((a, b) => {
    switch (sortBy.value) {
      case "down":
        return b.downBytes - a.downBytes || b.activeConnections - a.activeConnections;
      case "up":
        return b.upBytes - a.upBytes || b.activeConnections - a.activeConnections;
      case "live":
        return (
          b.liveDownBps + b.liveUpBps - (a.liveDownBps + a.liveUpBps) ||
          b.activeConnections - a.activeConnections
        );
      case "connections":
        return b.activeConnections - a.activeConnections || b.totalBytes - a.totalBytes;
      case "name":
        return a.appName.localeCompare(b.appName, "de");
      default:
        return (
          b.totalBytes - a.totalBytes ||
          b.liveDownBps + b.liveUpBps - (a.liveDownBps + a.liveUpBps) ||
          b.activeConnections - a.activeConnections
        );
    }
  });

  return rows;
});

const topUsageApps = computed(() => {
  if (!monitor.usageData) return [];
  const apps = monitor.usageData.apps.filter((a) => a.totalBytes > 0).slice(0, 8);
  const maxTotal = apps.reduce((max, a) => Math.max(max, a.totalBytes), 1);
  return apps.map((a) => ({
    ...a,
    downPct: Math.max(a.downBytes > 0 ? 1 : 0, (a.downBytes / maxTotal) * 100),
    upPct: Math.max(a.upBytes > 0 ? 1 : 0, (a.upBytes / maxTotal) * 100),
  }));
});

const filteredChangeEvents = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  return monitor.changeEvents.filter((ev) => {
    if (showUnreadOnly.value && ev.acknowledged) return false;
    if (!q) return true;
    return (
      ev.appName.toLowerCase().includes(q) ||
      ev.exePath.toLowerCase().includes(q) ||
      ev.summary.toLowerCase().includes(q)
    );
  });
});

const filteredFingerprints = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return monitor.fingerprints;
  return monitor.fingerprints.filter(
    (fp) =>
      fp.appName.toLowerCase().includes(q) ||
      fp.exePath.toLowerCase().includes(q) ||
      (fp.companyName && fp.companyName.toLowerCase().includes(q)) ||
      (fp.fileVersion && fp.fileVersion.toLowerCase().includes(q))
  );
});
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Applications & data usage</h1>
        <p>
          Local network statistics per Windows application, plus monitoring of version and
          file changes.
        </p>
      </div>
      <div class="actions">
        <label
          v-if="monitor.snapshot && monitor.snapshot.supported"
          class="checkbox-row compact-toggle"
        >
          <input
            type="checkbox"
            :checked="connection.startAsAdmin"
            :disabled="connection.startAsAdminBusy"
            @change="connection.toggleStartAsAdmin(($event.target as HTMLInputElement).checked)"
          />
          <span>Standardmäßig als Admin starten</span>
        </label>
        <button
          v-if="monitor.snapshot && monitor.snapshot.supported && !monitor.snapshot.isElevated"
          type="button"
          class="primary"
          :disabled="monitor.elevating"
          @click="monitor.restartAsAdmin"
        >
          {{ monitor.elevating ? "Restarting..." : "Restart as administrator" }}
        </button>
        <button
          type="button"
          :disabled="monitor.usageLoading || monitor.changesLoading"
          @click="refreshCurrent"
        >
          Refresh
        </button>
      </div>
    </header>

    <div v-if="monitor.elevateError" class="notice error" role="alert">
      {{ monitor.elevateError }}
    </div>

    <div
      v-if="monitor.snapshot && !monitor.snapshot.supported"
      class="notice warn"
      role="status"
    >
      Application tracking is currently supported on Windows only.
    </div>

    <div
      v-else-if="monitor.snapshot && !monitor.snapshot.etwActive"
      class="notice warn"
      role="status"
    >
      <div>
        <strong>Limited mode (without administrator privileges):</strong>
        Active connections and changes to app versions, publishers, and SHA-256 hashes are
        monitored. Run the app as an administrator to measure network traffic per app.
      </div>
      <div v-if="monitor.snapshot.etwError" class="field-hint" style="margin-top: 0.35rem">
        Detail: {{ monitor.snapshot.etwError }}
      </div>
    </div>

    <div class="toolbar" style="justify-content: space-between">
      <div class="segment-group" role="tablist" aria-label="Application monitor sections">
        <button
          type="button"
          role="tab"
          class="segment-btn"
          :class="{ active: activeTab === 'usage' }"
          :aria-selected="activeTab === 'usage'"
          @click="activeTab = 'usage'"
        >
          Data usage & live traffic
        </button>
        <button
          type="button"
          role="tab"
          class="segment-btn"
          :class="{ active: activeTab === 'changes' }"
          :aria-selected="activeTab === 'changes'"
          @click="activeTab = 'changes'"
        >
          Change log
          <span
            v-if="monitor.unacknowledgedCount > 0"
            class="status-tag warn tabular"
            style="margin-left: 0.4rem"
          >
            {{ monitor.unacknowledgedCount }}
          </span>
        </button>
        <button
          type="button"
          role="tab"
          class="segment-btn"
          :class="{ active: activeTab === 'apps' }"
          :aria-selected="activeTab === 'apps'"
          @click="
            activeTab = 'apps';
            monitor.fetchFingerprints();
          "
        >
          Tracked applications ({{ monitor.fingerprints.length }})
        </button>
      </div>

      <span
        v-if="monitor.snapshot"
        class="status-tag"
        :class="monitor.snapshot.etwActive ? 'ok' : 'neutral'"
      >
        {{ monitor.snapshot.etwActive ? "ETW traffic active" : "Connections and version scan only" }}
      </span>
    </div>

    <!-- Tab 1: Usage & live traffic -->
    <template v-if="activeTab === 'usage'">
      <div class="metrics-row">
        <div class="metric-box">
          <div class="metric-label">Download (period)</div>
          <div class="metric-value tabular">
            {{
              monitor.usageData ? formatTotalBytes(monitor.usageData.totalDownBytes) : "–"
            }}
          </div>
          <div class="metric-sub tabular">
            Live:
            {{
              monitor.snapshot && monitor.snapshot.etwActive
                ? formatByteRate(monitor.snapshot.totalDownBytesPerSec)
                : "–"
            }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Upload (period)</div>
          <div class="metric-value tabular">
            {{
              monitor.usageData ? formatTotalBytes(monitor.usageData.totalUpBytes) : "–"
            }}
          </div>
          <div class="metric-sub tabular">
            Live:
            {{
              monitor.snapshot && monitor.snapshot.etwActive
                ? formatByteRate(monitor.snapshot.totalUpBytesPerSec)
                : "–"
            }}
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Total (period)</div>
          <div class="metric-value tabular">
            {{
              monitor.usageData
                ? formatTotalBytes(
                    monitor.usageData.totalDownBytes + monitor.usageData.totalUpBytes
                  )
                : "–"
            }}
          </div>
          <div class="metric-sub tabular">
            {{ monitor.usageData ? monitor.usageData.apps.length : 0 }}
            app{{ monitor.usageData?.apps.length === 1 ? "" : "s" }} with network activity
          </div>
        </div>

        <div class="metric-box">
          <div class="metric-label">Active on the network</div>
          <div class="metric-value tabular">
            {{ monitor.snapshot ? monitor.snapshot.liveApps.length : 0 }} Apps
          </div>
          <div class="metric-sub tabular">
            {{ monitor.unacknowledgedCount }} unacknowledged version
            change{{ monitor.unacknowledgedCount === 1 ? "" : "s" }}
          </div>
        </div>
      </div>

      <section class="panel" aria-labelledby="app-top-heading">
        <div class="panel-header">
          <h2 id="app-top-heading">Data usage by application (top 8)</h2>
          <div class="segment-group" role="group" aria-label="Choose time range">
            <button
              v-for="opt in rangeOptions"
              :key="opt.value"
              type="button"
              class="segment-btn"
              :class="{ active: monitor.usageRange === opt.value }"
              :aria-pressed="monitor.usageRange === opt.value"
              @click="selectRange(opt.value)"
            >
              {{ opt.label }}
            </button>
          </div>
        </div>

        <div v-if="monitor.usageError" class="notice error" role="alert">
          {{ monitor.usageError }}
        </div>

        <p
          v-else-if="monitor.usageLoading && !monitor.usageData"
          class="empty-state"
          role="status"
        >
          Loading application statistics from the local database...
        </p>

        <p v-else-if="topUsageApps.length === 0" class="empty-state">
          No per-app byte measurements are available for this period.
          <template v-if="monitor.snapshot && !monitor.snapshot.etwActive">
            Run the app as an administrator to collect per-application network usage with ETW.
          </template>
          <template v-else>
            App traffic will appear here automatically.
          </template>
        </p>

        <template v-else>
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

          <div class="app-bar-list">
            <div v-for="app in topUsageApps" :key="app.exeKey" class="app-bar-row">
              <div class="app-bar-meta">
                <span class="app-bar-name">{{ app.appName }}</span>
                <span class="field-hint tabular">
                  {{ formatTotalBytes(app.totalBytes) }} (↓ {{ formatTotalBytes(app.downBytes) }} · ↑
                  {{ formatTotalBytes(app.upBytes) }})
                </span>
              </div>
              <div class="app-bar-track" aria-hidden="true">
                <div class="app-bar-down" :style="{ width: `${app.downPct}%` }"></div>
                <div class="app-bar-up" :style="{ width: `${app.upPct}%` }"></div>
              </div>
            </div>
          </div>
        </template>
      </section>

      <section class="panel" aria-labelledby="app-table-heading">
        <div class="panel-header">
          <h2 id="app-table-heading">Application details</h2>
          <span class="field-hint tabular">
            {{ combinedApps.length }} {{ combinedApps.length === 1 ? "entry" : "entries" }}
          </span>
        </div>

        <div class="toolbar">
          <input
            v-model="searchQuery"
            type="search"
            placeholder="Filter by application, publisher, version, or path..."
            aria-label="Filter applications"
          />
          <select v-model="sortBy" aria-label="Choose sort order">
            <option value="total">Sort by: total usage</option>
            <option value="down">Sortierung: Download</option>
            <option value="up">Sortierung: Upload</option>
            <option value="live">Sortierung: Live-Rate</option>
            <option value="connections">Sort by: active connections</option>
            <option value="name">Sortierung: Name (A-Z)</option>
          </select>
        </div>

        <p v-if="combinedApps.length === 0" class="empty-state">
          No applications match this filter.
        </p>

        <div v-else class="table-wrap">
          <table class="data-table">
            <thead>
              <tr>
                <th>Application</th>
                <th>Version</th>
                <th>Live (↓ / ↑)</th>
                <th>Download</th>
                <th>Upload</th>
                <th>Total</th>
                <th>Connections</th>
              </tr>
            </thead>
            <tbody>
              <template v-for="row in combinedApps" :key="row.exeKey">
                <tr>
                  <td>
                    <button
                      type="button"
                      class="app-row-btn"
                      :aria-expanded="expandedKey === row.exeKey"
                      @click="toggleExpand(row.exeKey)"
                    >
                      <strong>{{ row.appName }}</strong>
                      <span v-if="row.companyName" class="field-hint">{{ row.companyName }}</span>
                    </button>
                  </td>
                  <td class="tabular">
                    {{ row.fileVersion || row.productVersion || "–" }}
                  </td>
                  <td class="tabular">
                    <template v-if="monitor.snapshot?.etwActive">
                      {{ formatByteRate(row.liveDownBps) }} / {{ formatByteRate(row.liveUpBps) }}
                    </template>
                    <template v-else>–</template>
                  </td>
                  <td class="tabular">{{ formatTotalBytes(row.downBytes) }}</td>
                  <td class="tabular">{{ formatTotalBytes(row.upBytes) }}</td>
                  <td class="tabular">
                    <strong>{{ formatTotalBytes(row.totalBytes) }}</strong>
                  </td>
                  <td class="tabular">
                    <span
                      class="status-tag"
                      :class="row.activeConnections > 0 ? 'ok' : 'neutral'"
                    >
                      {{ row.activeConnections }}
                    </span>
                  </td>
                </tr>
                <tr v-if="expandedKey === row.exeKey" class="app-detail-row">
                  <td colspan="7">
                    <div class="app-detail-box">
                      <div>
                        <span class="field-hint">File path: </span>
                        <code class="app-path-code">{{ row.exePath }}</code>
                      </div>
                      <button
                        type="button"
                        class="copy-btn"
                        @click="copyText(`path-${row.exeKey}`, row.exePath)"
                      >
                        {{ copiedKey === `path-${row.exeKey}` ? "Copied" : "Copy path" }}
                      </button>
                    </div>
                  </td>
                </tr>
              </template>
            </tbody>
          </table>
        </div>
      </section>
    </template>

    <!-- Tab 2: Version & binary change events -->
    <template v-else-if="activeTab === 'changes'">
      <section class="panel" aria-labelledby="changes-heading">
        <div class="panel-header">
          <h2 id="changes-heading">Detected version and file changes</h2>
          <div class="actions">
            <button
              type="button"
              class="small"
              :aria-pressed="showUnreadOnly"
              @click="showUnreadOnly = !showUnreadOnly"
            >
              {{ showUnreadOnly ? "Show all" : "Unread only" }}
            </button>
            <button
              v-if="monitor.unacknowledgedCount > 0"
              type="button"
              class="small primary"
              @click="monitor.acknowledgeAllEvents"
            >
              Mark all as read
            </button>
          </div>
        </div>

        <div v-if="monitor.changesError" class="notice error" role="alert">
          {{ monitor.changesError }}
        </div>

        <div class="toolbar">
          <input
            v-model="searchQuery"
            type="search"
            placeholder="Filter by application, path, or change..."
            aria-label="Filter changes"
          />
        </div>

        <p
          v-if="monitor.changesLoading && monitor.changeEvents.length === 0"
          class="empty-state"
          role="status"
        >
          Loading change log...
        </p>

        <p v-else-if="filteredChangeEvents.length === 0" class="empty-state">
          <template v-if="showUnreadOnly">
            No unread changes.
          </template>
          <template v-else>
            No version or file changes have been recorded yet. Changes to a known app’s version,
            publisher, or SHA-256 hash will appear here and as a desktop notification.
          </template>
        </p>

        <div v-else class="change-list">
          <article
            v-for="ev in filteredChangeEvents"
            :key="ev.id"
            class="change-item"
            :class="{ unread: !ev.acknowledged }"
          >
            <div class="change-item-head">
              <div>
                <strong>{{ ev.appName }}</strong>
                <span
                  class="status-tag"
                  :class="changeKindMeta(ev.changeKind).cls"
                  style="margin-left: 0.5rem"
                >
                  {{ changeKindMeta(ev.changeKind).label }}
                </span>
                <span v-if="!ev.acknowledged" class="status-tag warn" style="margin-left: 0.4rem">
                  New
                </span>
              </div>
              <div class="actions">
                <span class="field-hint tabular">{{ formatDateTime(ev.detectedTs) }}</span>
                <button
                  v-if="!ev.acknowledged"
                  type="button"
                  class="small"
                  @click="monitor.acknowledgeEvent(ev.id)"
                >
                  Acknowledge
                </button>
              </div>
            </div>

            <p class="change-summary tabular">{{ ev.summary }}</p>

            <div class="change-meta">
              <code class="app-path-code">{{ ev.exePath }}</code>
              <span v-if="ev.oldSha256 && ev.newSha256 && ev.oldSha256 !== ev.newSha256" class="field-hint tabular">
                SHA-256: {{ shortHash(ev.oldSha256) }} -> {{ shortHash(ev.newSha256) }}
              </span>
            </div>
          </article>
        </div>
      </section>
    </template>

    <!-- Tab 3: Registered app fingerprints -->
    <template v-else>
      <section class="panel" aria-labelledby="fingerprints-heading">
        <div class="panel-header">
          <h2 id="fingerprints-heading">Monitored applications (fingerprints)</h2>
          <span class="field-hint tabular">
            {{ filteredFingerprints.length }}
            {{ filteredFingerprints.length === 1 ? "entry" : "entries" }}
          </span>
        </div>

        <div v-if="monitor.fingerprintsError" class="notice error" role="alert">
          {{ monitor.fingerprintsError }}
        </div>

        <div class="toolbar">
          <input
            v-model="searchQuery"
            type="search"
            placeholder="Filter by application, publisher, version, or path..."
            aria-label="Filter fingerprints"
          />
        </div>

        <p
          v-if="monitor.fingerprintsLoading && monitor.fingerprints.length === 0"
          class="empty-state"
          role="status"
        >
          Loading application fingerprints...
        </p>

        <p v-else-if="filteredFingerprints.length === 0" class="empty-state">
          No applications have been recorded yet. Once programs use network connections, their
          version information and SHA-256 hashes are recorded here.
        </p>

        <div v-else class="table-wrap">
          <table class="data-table">
            <thead>
              <tr>
                <th>Application</th>
                <th>File version</th>
                <th>Size</th>
                <th>SHA-256</th>
                <th>Zuletzt gesehen</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="fp in filteredFingerprints" :key="fp.exeKey">
                <td>
                  <div><strong>{{ fp.appName }}</strong></div>
                  <div v-if="fp.companyName" class="field-hint">{{ fp.companyName }}</div>
                  <div class="field-hint app-path-small">{{ fp.exePath }}</div>
                </td>
                <td class="tabular">
                  <div>{{ fp.fileVersion || "–" }}</div>
                  <div
                    v-if="fp.productVersion && fp.productVersion !== fp.fileVersion"
                    class="field-hint"
                  >
                    Produkt: {{ fp.productVersion }}
                  </div>
                </td>
                <td class="tabular">{{ fp.fileSize > 0 ? formatTotalBytes(fp.fileSize) : "–" }}</td>
                <td class="tabular">
                  <div v-if="fp.sha256" class="hash-cell">
                    <code>{{ shortHash(fp.sha256) }}</code>
                    <button
                      type="button"
                      class="copy-btn"
                      @click="copyText(`sha-${fp.exeKey}`, fp.sha256)"
                    >
                      {{ copiedKey === `sha-${fp.exeKey}` ? "Copied" : "Copy" }}
                    </button>
                  </div>
                  <span v-else>–</span>
                </td>
                <td class="tabular">{{ formatDateTime(fp.lastSeenTs) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>
    </template>
  </div>
</template>
