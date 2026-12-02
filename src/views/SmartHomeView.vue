<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { useFritzStore, type HistoryRange, type SmartHomeDevice } from "../stores/fritz";

const emit = defineEmits<{
  (e: "open-connection"): void;
}>();

const fritz = useFritzStore();
let refreshTimer: number | null = null;

const selectedHistoryAin = ref<string | null>(null);
const historyRange = ref<HistoryRange>("day");
const rangeOptions: { value: HistoryRange; label: string }[] = [
  { value: "day", label: "Tag" },
  { value: "week", label: "Woche" },
  { value: "month", label: "Monat" },
  { value: "threeMonths", label: "3 Monate" },
  { value: "year", label: "Jahr" },
];

const selectedHistoryDevice = computed<SmartHomeDevice | null>(() => {
  if (!selectedHistoryAin.value) return null;
  return fritz.smartDevices.find((d) => d.ain === selectedHistoryAin.value) ?? null;
});

function openHistory(device: SmartHomeDevice) {
  if (selectedHistoryAin.value === device.ain) {
    selectedHistoryAin.value = null;
    return;
  }
  selectedHistoryAin.value = device.ain;
  fritz.fetchSmartHomeHistory(device.ain, historyRange.value);
}

function selectHistoryRange(range: HistoryRange) {
  historyRange.value = range;
  if (selectedHistoryAin.value) {
    fritz.fetchSmartHomeHistory(selectedHistoryAin.value, range);
  }
}

function adjustTemp(device: SmartHomeDevice, delta: number) {
  const current = device.targetTempCelsius ?? 20.0;
  const next = Math.max(8.0, Math.min(28.0, Math.round((current + delta) * 2) / 2));
  fritz.setSmartTargetTemp(device.ain, next);
}

const smartChart = computed(() => {
  const pts = fritz.smartHistoryPoints;
  if (pts.length < 2) {
    return { tempPath: "", powerPath: "", hasTemp: false, hasPower: false, maxTemp: "", maxPower: "" };
  }
  const width = 640;
  const height = 160;
  const pad = 12;
  const usable = height - pad * 2;

  const temps = pts.map((p) => p.avgTempC).filter((v): v is number => v !== null);
  const powers = pts.map((p) => p.avgPowerW).filter((v): v is number => v !== null);

  const hasTemp = temps.length >= 2;
  const hasPower = powers.length >= 2;

  const minT = hasTemp ? Math.min(...temps) - 1 : 0;
  const maxT = hasTemp ? Math.max(...temps) + 1 : 30;
  const spanT = Math.max(2, maxT - minT);

  const maxP = hasPower ? Math.max(5, ...powers) * 1.15 : 10;

  const tempPath = hasTemp
    ? pts
        .map((p, idx) => {
          if (p.avgTempC === null) return null;
          const x = (idx / (pts.length - 1)) * width;
          const y = pad + usable * (1 - (p.avgTempC - minT) / spanT);
          return `${x.toFixed(1)},${y.toFixed(1)}`;
        })
        .filter(Boolean)
        .join(" ")
    : "";

  const powerPath = hasPower
    ? pts
        .map((p, idx) => {
          if (p.avgPowerW === null) return null;
          const x = (idx / (pts.length - 1)) * width;
          const y = pad + usable * (1 - p.avgPowerW / maxP);
          return `${x.toFixed(1)},${y.toFixed(1)}`;
        })
        .filter(Boolean)
        .join(" ")
    : "";

  return {
    tempPath,
    powerPath,
    hasTemp,
    hasPower,
    maxTemp: hasTemp ? `${de1.format(maxT)} °C` : "",
    maxPower: hasPower ? `${de1.format(maxP)} W` : "",
  };
});

const de1 = new Intl.NumberFormat("de-DE", {
  minimumFractionDigits: 1,
  maximumFractionDigits: 1,
});
const de2 = new Intl.NumberFormat("de-DE", {
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
});

onMounted(() => {
  fritz.fetchSmartHome();
  refreshTimer = window.setInterval(() => {
    if (!fritz.smartLoading && !fritz.switchingAin) {
      fritz.fetchSmartHome();
    }
  }, 15_000);
});

onUnmounted(() => {
  if (refreshTimer !== null) {
    window.clearInterval(refreshTimer);
  }
});

const totalWatts = computed(() => {
  const metered = fritz.smartDevices.filter(
    (d) => d.present && d.powerWatts !== null
  );
  if (metered.length === 0) return null;
  return metered.reduce((sum, d) => sum + (d.powerWatts ?? 0), 0);
});

function formatTemp(val: number): string {
  return `${de1.format(val)} °C`;
}

function formatWatts(val: number): string {
  return `${de2.format(val)} W`;
}

function formatKwh(val: number): string {
  return `${de2.format(val)} kWh`;
}
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Smart Home</h1>
        <p class="tabular">
          <template v-if="fritz.smartDevices.length > 0">
            {{ fritz.smartDevices.filter((d) => d.present).length }} von
            {{ fritz.smartDevices.length }} Geräten erreichbar
            <template v-if="totalWatts !== null">
              · Gesamtleistung aktuell {{ formatWatts(totalWatts) }}
            </template>
          </template>
          <template v-else>
            Schaltzustand, Temperatur und Stromverbrauch verbundener Smart-Home-Geräte.
          </template>
        </p>
      </div>
      <button type="button" :disabled="fritz.smartLoading" @click="fritz.fetchSmartHome">
        {{ fritz.smartLoading ? "Lädt..." : "Aktualisieren" }}
      </button>
    </header>

    <div v-if="fritz.smartError" class="notice error" role="alert">
      <div>Smart-Home-Daten konnten nicht geladen werden: {{ fritz.smartError }}</div>
      <div class="notice-actions">
        <button type="button" class="small" @click="emit('open-connection')">
          Verbindung prüfen
        </button>
      </div>
    </div>

    <p v-if="fritz.smartLoading && fritz.smartDevices.length === 0" class="empty-state" role="status">
      Smart-Home-Geräte werden von der FRITZ!Box abgerufen...
    </p>

    <section
      v-else-if="fritz.smartDevices.length === 0 && !fritz.smartError"
      class="panel"
    >
      <p class="empty-state">
        Keine Smart-Home-Geräte an dieser FRITZ!Box gefunden. Prüfe in der FRITZ!Box-Oberfläche
        unter Smart Home, ob DECT-ULE- oder Zigbee-Geräte angemeldet sind und der Benutzer die
        Smart-Home-Berechtigung besitzt.
      </p>
    </section>

    <div v-else class="smart-grid">
      <article v-for="device in fritz.smartDevices" :key="device.ain" class="smart-card">
        <div class="smart-card-head">
          <div>
            <h2>{{ device.name }}</h2>
            <p class="smart-product">{{ device.productName }}</p>
          </div>
          <span class="status-tag" :class="device.present ? 'ok' : 'error'">
            {{ device.present ? "Verbunden" : "Offline" }}
          </span>
        </div>

        <dl class="smart-metrics">
          <div v-if="device.hasSwitch" class="smart-metric-item">
            <dt>Schaltzustand</dt>
            <dd>
              <span
                class="status-tag"
                :class="device.switchOn ? 'ok' : 'neutral'"
              >
                {{
                  device.switchOn === null
                    ? "Unbekannt"
                    : device.switchOn
                      ? "Eingeschaltet"
                      : "Ausgeschaltet"
                }}
              </span>
            </dd>
          </div>

          <div v-if="device.temperatureCelsius !== null" class="smart-metric-item">
            <dt>Temperatur</dt>
            <dd class="tabular">
              {{ formatTemp(device.temperatureCelsius) }}
              <span v-if="device.targetTempCelsius !== null" class="field-hint">
                (Soll: {{ formatTemp(device.targetTempCelsius) }})
              </span>
            </dd>
          </div>

          <div v-if="device.powerWatts !== null" class="smart-metric-item">
            <dt>Leistung aktuell</dt>
            <dd class="tabular">{{ formatWatts(device.powerWatts) }}</dd>
          </div>

          <div v-if="device.energyKwh !== null" class="smart-metric-item">
            <dt>Gesamtenergie</dt>
            <dd class="tabular">{{ formatKwh(device.energyKwh) }}</dd>
          </div>

          <div v-if="device.voltageVolts !== null" class="smart-metric-item">
            <dt>Netzspannung</dt>
            <dd class="tabular">{{ de1.format(device.voltageVolts) }} V</dd>
          </div>

          <div v-if="device.batteryPercent !== null" class="smart-metric-item">
            <dt>Batterie</dt>
            <dd class="tabular">
              <span :class="device.batteryLow ? 'status-tag warn' : ''">
                {{ device.batteryPercent }} %
              </span>
            </dd>
          </div>
        </dl>

        <div
          v-if="device.hasSwitch || device.hasThermostat || device.temperatureCelsius !== null || device.powerWatts !== null"
          class="smart-card-actions actions"
        >
          <template v-if="device.hasThermostat">
            <button
              type="button"
              class="small"
              :disabled="!device.present || fritz.switchingAin === device.ain"
              @click="adjustTemp(device, -0.5)"
            >
              −0,5 °C
            </button>
            <button
              type="button"
              class="small"
              :disabled="!device.present || fritz.switchingAin === device.ain"
              @click="adjustTemp(device, 0.5)"
            >
              +0,5 °C
            </button>
            <button
              type="button"
              class="small"
              :disabled="!device.present || fritz.switchingAin === device.ain"
              @click="fritz.setSmartTargetTemp(device.ain, 0)"
            >
              Heizung aus
            </button>
          </template>

          <button
            v-if="device.temperatureCelsius !== null || device.powerWatts !== null"
            type="button"
            class="small"
            @click="openHistory(device)"
          >
            {{ selectedHistoryAin === device.ain ? "Verlauf schließen" : "Verlauf" }}
          </button>

          <button
            v-if="device.hasSwitch"
            type="button"
            :class="device.switchOn ? '' : 'primary'"
            :disabled="!device.present || device.switchLocked || fritz.switchingAin === device.ain"
            @click="fritz.toggleSmartSwitch(device.ain, !device.switchOn)"
          >
            <template v-if="fritz.switchingAin === device.ain">
              Schaltet...
            </template>
            <template v-else-if="device.switchLocked">
              Schaltsperre aktiv
            </template>
            <template v-else>
              {{ device.switchOn ? "Ausschalten" : "Einschalten" }}
            </template>
          </button>
        </div>
      </article>
    </div>

    <section
      v-if="selectedHistoryDevice"
      class="panel"
      style="margin-top: 1.25rem"
      aria-labelledby="smart-history-heading"
    >
      <div class="panel-header">
        <h2 id="smart-history-heading">Verlauf: {{ selectedHistoryDevice.name }}</h2>
        <div class="segment-group" role="group" aria-label="Smart-Home Zeitraum">
          <button
            v-for="opt in rangeOptions"
            :key="opt.value"
            type="button"
            class="segment-btn"
            :class="{ active: historyRange === opt.value }"
            @click="selectHistoryRange(opt.value)"
          >
            {{ opt.label }}
          </button>
        </div>
      </div>

      <p v-if="fritz.smartHistoryLoading" class="empty-state" role="status">
        Verlauf wird geladen...
      </p>
      <p v-else-if="fritz.smartHistoryPoints.length < 2" class="empty-state">
        Noch zu wenige Messpunkte für diesen Zeitraum erfasst. Messwerte werden bei jedem Abruf
        automatisch in der Datenbank gespeichert.
      </p>
      <template v-else>
        <div class="chart-header-meta">
          <div class="chart-legend" style="margin-bottom: 0">
            <span v-if="smartChart.hasPower" class="legend-item">
              <span class="legend-swatch down" aria-hidden="true"></span>
              Leistung (max. {{ smartChart.maxPower }})
            </span>
            <span v-if="smartChart.hasTemp" class="legend-item">
              <span class="legend-swatch up" aria-hidden="true"></span>
              Temperatur (max. {{ smartChart.maxTemp }})
            </span>
          </div>
          <span class="field-hint tabular">
            {{ fritz.smartHistoryPoints.length }} Messpunkte
          </span>
        </div>

        <svg
          class="throughput-svg"
          viewBox="0 0 640 160"
          preserveAspectRatio="none"
          role="img"
          aria-label="Temperatur- und Leistungsverlauf"
        >
          <polyline
            v-if="smartChart.powerPath"
            fill="none"
            stroke="var(--down-stroke)"
            stroke-width="2"
            :points="smartChart.powerPath"
          />
          <polyline
            v-if="smartChart.tempPath"
            fill="none"
            stroke="var(--up-stroke)"
            stroke-width="2"
            :points="smartChart.tempPath"
          />
        </svg>
      </template>
    </section>
  </div>
</template>
