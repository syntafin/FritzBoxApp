<script setup lang="ts">
import { computed, onMounted, onUnmounted } from "vue";
import { useFritzStore } from "../stores/fritz";

const emit = defineEmits<{
  (e: "open-connection"): void;
}>();

const fritz = useFritzStore();
let refreshTimer: number | null = null;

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

        <div v-if="device.hasSwitch" class="smart-card-actions">
          <button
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
  </div>
</template>
