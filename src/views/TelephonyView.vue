<script setup lang="ts">
import { computed, onMounted, ref, watch, type ComponentPublicInstance } from "vue";
import { useTelephonyStore, type TamMessage } from "../stores/telephony";

const TAM_VOLUME_KEY = "fritzbox_tam_volume";

function loadSavedVolume(): number {
  try {
    const raw = localStorage.getItem(TAM_VOLUME_KEY);
    if (raw !== null) {
      const parsed = Number(raw);
      if (Number.isFinite(parsed) && parsed >= 0 && parsed <= 100) {
        return Math.round(parsed);
      }
    }
  } catch {
    // Ignore storage errors
  }
  return 35;
}

const emit = defineEmits<{
  (e: "open-connection"): void;
}>();

const tel = useTelephonyStore();

type SubTab = "calls" | "tam" | "phonebook";
const activeTab = ref<SubTab>("calls");

const callFilter = ref<"all" | "incoming" | "missed" | "outgoing">("all");
const callSearch = ref("");
const contactSearch = ref("");
const quickDialNumber = ref("");
const confirmDeleteKey = ref<string | null>(null);
const confirmDeleteAllTam = ref(false);
const confirmBlockNumber = ref<string | null>(null);
const tamVolume = ref<number>(loadSavedVolume());
let activeAudioEl: HTMLAudioElement | null = null;

watch(tamVolume, (val) => {
  const clamped = Math.max(0, Math.min(100, Math.round(val)));
  try {
    localStorage.setItem(TAM_VOLUME_KEY, String(clamped));
  } catch {
    // Ignore storage errors
  }
  if (activeAudioEl) {
    activeAudioEl.volume = clamped / 100;
  }
});

function bindTamAudio(el: Element | ComponentPublicInstance | null) {
  const audio = el instanceof HTMLAudioElement ? el : null;
  activeAudioEl = audio;
  if (audio) {
    // Set safe volume BEFORE starting playback to avoid 100% spikes on headphones.
    audio.volume = tamVolume.value / 100;
    audio.play().catch(() => {
      // Browser autoplay policy may block play until user clicks play manually
    });
  }
}

function onAudioVolumeChange(event: Event) {
  const audio = event.target as HTMLAudioElement | null;
  if (!audio) return;
  const pct = Math.round(audio.volume * 100);
  if (pct !== tamVolume.value) {
    tamVolume.value = pct;
  }
}

function callRemoteNumber(call: { callType: string; caller: string; called: string }): string {
  return call.callType === "outgoing" || call.callType === "active_outgoing"
    ? call.called
    : call.caller;
}

function submitQuickDial() {
  if (!quickDialNumber.value.trim()) return;
  tel.dialNumber(quickDialNumber.value);
}

onMounted(() => {
  tel.startCallMonitorListeners();
  if (tel.calls.length === 0 && !tel.callsLoading) {
    tel.fetchCalls();
  }
  if (tel.contacts.length === 0 && !tel.contactsLoading) {
    tel.fetchContacts();
  }
  if (tel.tams.length === 0 && !tel.tamLoading) {
    tel.fetchTam();
  }
});

const filteredCalls = computed(() => {
  const q = callSearch.value.trim().toLowerCase();
  return tel.calls.filter((call) => {
    if (callFilter.value === "incoming" && call.callType !== "incoming" && call.callType !== "active_incoming") {
      return false;
    }
    if (callFilter.value === "missed" && call.callType !== "missed" && call.callType !== "rejected") {
      return false;
    }
    if (callFilter.value === "outgoing" && call.callType !== "outgoing" && call.callType !== "active_outgoing") {
      return false;
    }
    if (!q) return true;
    return (
      call.name.toLowerCase().includes(q) ||
      call.caller.toLowerCase().includes(q) ||
      call.called.toLowerCase().includes(q) ||
      call.device.toLowerCase().includes(q)
    );
  });
});

const filteredContacts = computed(() => {
  const q = contactSearch.value.trim().toLowerCase();
  if (!q) return tel.contacts;
  return tel.contacts.filter(
    (c) =>
      c.name.toLowerCase().includes(q) ||
      c.numbers.some((n) => n.number.toLowerCase().includes(q))
  );
});

function callTypeLabel(type: string): string {
  switch (type) {
    case "incoming":
      return "Eingehend";
    case "missed":
      return "Verpasst";
    case "outgoing":
      return "Ausgehend";
    case "active_incoming":
      return "Aktiv (ein)";
    case "active_outgoing":
      return "Aktiv (aus)";
    case "rejected":
      return "Abgewiesen";
    default:
      return "Unbekannt";
  }
}

function callTypeClass(type: string): string {
  if (type === "missed" || type === "rejected") return "error";
  if (type === "active_incoming" || type === "active_outgoing") return "warn";
  if (type === "incoming") return "ok";
  return "neutral";
}

function numberTypeLabel(raw: string): string {
  switch (raw.toLowerCase()) {
    case "mobile":
      return "Mobil";
    case "home":
      return "Privat";
    case "work":
      return "Geschäftlich";
    case "fax_work":
    case "fax_home":
      return "Fax";
    default:
      return raw;
  }
}

function msgKey(msg: TamMessage): string {
  return `${msg.tamIndex}:${msg.messageIndex}`;
}

async function confirmAndDelete(msg: TamMessage) {
  confirmDeleteKey.value = null;
  await tel.deleteTamMessage(msg);
}

function refreshCurrentTab() {
  if (activeTab.value === "calls") {
    tel.fetchCalls();
  } else if (activeTab.value === "tam") {
    tel.fetchTam();
  } else {
    tel.fetchContacts();
  }
}
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Telefonie</h1>
        <p>Laufende Anrufe, Anrufliste, Anrufbeantworter und Telefonbuch.</p>
      </div>
      <div class="actions">
        <span
          class="status-tag"
          :class="tel.callmonitorStatus.connected ? 'ok' : 'neutral'"
          :title="tel.callmonitorStatus.lastError || 'TCP Port 1012 verbunden'"
        >
          {{ tel.callmonitorStatus.connected ? "CallMonitor aktiv" : "CallMonitor inaktiv" }}
        </span>
        <button type="button" @click="refreshCurrentTab">Aktualisieren</button>
      </div>
    </header>

    <!-- Live active calls from CallMonitor -->
    <section v-if="tel.activeCalls.length > 0" class="panel" aria-labelledby="live-calls-heading">
      <h2 id="live-calls-heading">Laufende Anrufe</h2>
      <div class="form-grid" style="max-width: none">
        <div v-for="call in tel.activeCalls" :key="call.connectionId" class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.35rem">
            <strong>
              {{ tel.resolveContactName(call.remoteNumber) || call.remoteNumber }}
            </strong>
            <span class="status-tag" :class="call.state === 'connected' ? 'ok' : 'warn'">
              {{
                call.state === "connected"
                  ? "Verbunden"
                  : call.direction === "incoming"
                    ? "Klingelt (eingehend)"
                    : "Ruft an (ausgehend)"
              }}
            </span>
          </div>
          <div class="field-hint tabular">
            Rufnummer: {{ call.remoteNumber }}
            <template v-if="call.localNumber"> · Leitung: {{ call.localNumber }}</template>
            · Beginn: {{ call.startedAt }}
          </div>
        </div>
      </div>
    </section>

    <div
      v-if="!tel.callmonitorStatus.connected && tel.callmonitorStatus.lastError"
      class="notice"
      role="status"
    >
      <strong>Hinweis zu laufenden Anrufen:</strong> {{ tel.callmonitorStatus.lastError }}
    </div>

    <div
      v-if="tel.dialStatus"
      class="notice"
      :class="tel.dialStatus.ok ? 'ok' : 'error'"
      role="status"
    >
      {{ tel.dialStatus.message }}
    </div>

    <form class="toolbar" @submit.prevent="submitQuickDial">
      <input
        v-model="quickDialNumber"
        type="search"
        aria-label="Schnellwahl-Rufnummer"
        placeholder="Schnellwahl über SIP-Client (z. B. 030123456)..."
      />
      <button type="submit" class="primary" :disabled="!quickDialNumber.trim()">
        Anrufen
      </button>
    </form>

    <!-- Sub-Navigation Tabs -->
    <div class="segment-group" role="tablist" aria-label="Telefonie-Bereiche" style="margin-bottom: 1.25rem">
      <button
        type="button"
        role="tab"
        class="segment-btn"
        :class="{ active: activeTab === 'calls' }"
        :aria-selected="activeTab === 'calls'"
        @click="activeTab = 'calls'"
      >
        Anrufliste ({{ tel.calls.length }})
      </button>
      <button
        type="button"
        role="tab"
        class="segment-btn"
        :class="{ active: activeTab === 'tam' }"
        :aria-selected="activeTab === 'tam'"
        @click="activeTab = 'tam'"
      >
        Anrufbeantworter ({{ tel.tamMessages.length
        }}<template v-if="tel.unreadTamCount > 0">, {{ tel.unreadTamCount }} neu</template>)
      </button>
      <button
        type="button"
        role="tab"
        class="segment-btn"
        :class="{ active: activeTab === 'phonebook' }"
        :aria-selected="activeTab === 'phonebook'"
        @click="activeTab = 'phonebook'"
      >
        Telefonbuch ({{ tel.contacts.length }})
      </button>
    </div>

    <!-- Tab 1: Call List -->
    <section v-if="activeTab === 'calls'" class="panel">
      <div
        v-if="tel.blockStatus"
        class="notice"
        :class="tel.blockStatus.ok ? 'ok' : 'error'"
        role="status"
      >
        {{ tel.blockStatus.message }}
      </div>

      <div v-if="tel.callsError" class="notice error" role="alert">
        <div>Anrufliste konnte nicht geladen werden: {{ tel.callsError }}</div>
        <div class="notice-actions">
          <button type="button" class="small" @click="emit('open-connection')">
            Verbindung prüfen
          </button>
        </div>
      </div>

      <div class="toolbar">
        <input
          v-model="callSearch"
          type="search"
          aria-label="Anrufliste durchsuchen"
          placeholder="Nach Name, Nummer oder Gerät suchen..."
        />
        <div class="segment-group" role="group" aria-label="Anruftyp filtern">
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'all' }"
            @click="callFilter = 'all'"
          >
            Alle
          </button>
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'incoming' }"
            @click="callFilter = 'incoming'"
          >
            Eingehend
          </button>
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'missed' }"
            @click="callFilter = 'missed'"
          >
            Verpasst
          </button>
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'outgoing' }"
            @click="callFilter = 'outgoing'"
          >
            Ausgehend
          </button>
        </div>
      </div>

      <p v-if="tel.callsLoading && tel.calls.length === 0" class="empty-state" role="status">
        Anrufliste wird von der FRITZ!Box geladen...
      </p>

      <p v-else-if="filteredCalls.length === 0" class="empty-state">
        Keine Anrufe für den aktuellen Filter gefunden.
      </p>

      <div v-else class="table-wrap">
        <table class="data-table">
          <thead>
            <tr>
              <th>Typ</th>
              <th>Kontakt / Rufnummer</th>
              <th>Datum</th>
              <th>Dauer</th>
              <th>Gerät</th>
              <th>Aktion</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="call in filteredCalls" :key="call.id || `${call.date}-${call.caller}`">
              <td>
                <span class="status-tag" :class="callTypeClass(call.callType)">
                  {{ callTypeLabel(call.callType) }}
                </span>
              </td>
              <td>
                <strong>
                  {{
                    call.name ||
                    (call.callType === "outgoing" || call.callType === "active_outgoing"
                      ? call.called
                      : call.caller) ||
                    "Unbekannt"
                  }}
                </strong>
                <div
                  v-if="call.name"
                  class="field-hint tabular"
                >
                  {{
                    call.callType === "outgoing" || call.callType === "active_outgoing"
                      ? call.called
                      : call.caller
                  }}
                </div>
              </td>
              <td class="tabular">{{ call.date }}</td>
              <td class="tabular">{{ call.duration || "0:00" }}</td>
              <td>{{ call.device || "Nicht gemeldet" }}</td>
              <td>
                <div class="actions">
                  <button
                    v-if="callRemoteNumber(call)"
                    type="button"
                    class="small primary"
                    @click="tel.dialNumber(callRemoteNumber(call))"
                  >
                    Anrufen
                  </button>

                  <template
                    v-if="
                      (call.callType === 'incoming' ||
                        call.callType === 'missed' ||
                        call.callType === 'rejected') &&
                      call.caller
                    "
                  >
                    <template v-if="confirmBlockNumber === call.caller">
                      <button
                        type="button"
                        class="small primary"
                        :disabled="tel.blockingNumber === call.caller"
                        @click="
                          confirmBlockNumber = null;
                          tel.blockPhoneNumber(call.caller, call.name);
                        "
                      >
                        Wirklich sperren
                      </button>
                      <button
                        type="button"
                        class="small"
                        @click="confirmBlockNumber = null"
                      >
                        Abbrechen
                      </button>
                    </template>
                    <button
                      v-else
                      type="button"
                      class="small"
                      :disabled="tel.blockingNumber === call.caller"
                      @click="confirmBlockNumber = call.caller"
                    >
                      Sperren
                    </button>
                  </template>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- Tab 2: Answering Machine (TAM) -->
    <section v-else-if="activeTab === 'tam'" class="panel">
      <div v-if="tel.tamError" class="notice error" role="alert">
        {{ tel.tamError }}
      </div>

      <div v-if="tel.tamMessages.length > 0" class="toolbar" style="justify-content: space-between">
        <div class="actions">
          <button
            v-if="tel.unreadTamCount > 0"
            type="button"
            class="small"
            :disabled="tel.tamBulkBusy"
            @click="tel.markAllTamRead"
          >
            {{ tel.tamBulkBusy ? "Markiert..." : `Alle als gehört markieren (${tel.unreadTamCount})` }}
          </button>

          <template v-if="confirmDeleteAllTam">
            <button
              type="button"
              class="small primary"
              :disabled="tel.tamBulkBusy"
              @click="
                confirmDeleteAllTam = false;
                tel.deleteAllTamMessages();
              "
            >
              Wirklich alle {{ tel.tamMessages.length }} löschen
            </button>
            <button
              type="button"
              class="small"
              :disabled="tel.tamBulkBusy"
              @click="confirmDeleteAllTam = false"
            >
              Abbrechen
            </button>
          </template>
          <button
            v-else
            type="button"
            class="small"
            :disabled="tel.tamBulkBusy"
            @click="confirmDeleteAllTam = true"
          >
            Alle löschen
          </button>
        </div>

        <label class="volume-control" for="tam-volume">
          <span>Lautstärke</span>
          <input
            id="tam-volume"
            v-model.number="tamVolume"
            type="range"
            min="0"
            max="100"
            step="5"
          />
          <span class="tabular volume-value">{{ tamVolume }} %</span>
        </label>
      </div>

      <p v-if="tel.tamLoading && tel.tamMessages.length === 0" class="empty-state" role="status">
        Anrufbeantworter-Nachrichten werden geladen...
      </p>

      <p v-else-if="tel.tamMessages.length === 0" class="empty-state">
        Keine Nachrichten auf dem Anrufbeantworter vorhanden.
      </p>

      <div v-else class="form-grid" style="max-width: none">
        <article v-for="msg in tel.tamMessages" :key="msgKey(msg)" class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.4rem">
            <div>
              <strong>{{ msg.name || msg.caller || "Unbekannter Anrufer" }}</strong>
              <span
                v-if="msg.name && msg.caller"
                class="field-hint tabular"
                style="margin-left: 0.5rem"
              >
                {{ msg.caller }}
              </span>
            </div>
            <span class="status-tag" :class="msg.isNew ? 'warn' : 'neutral'">
              {{ msg.isNew ? "Neu" : "Gehört" }}
            </span>
          </div>

          <div class="field-hint tabular" style="margin-bottom: 0.75rem">
            {{ msg.date }} · Dauer: {{ msg.duration }}
          </div>

          <div class="actions">
            <button
              type="button"
              class="small primary"
              :disabled="!msg.path || tel.audioLoadingKey === msgKey(msg)"
              @click="tel.playTamMessage(msg)"
            >
              <template v-if="tel.audioLoadingKey === msgKey(msg)">Lädt Audio...</template>
              <template v-else-if="tel.playingKey === msgKey(msg)">Player schließen</template>
              <template v-else>Abhören</template>
            </button>

            <button
              v-if="msg.caller"
              type="button"
              class="small"
              @click="tel.dialNumber(msg.caller)"
            >
              Zurückrufen
            </button>

            <button
              type="button"
              class="small"
              :disabled="tel.tamActionKey === msgKey(msg)"
              @click="tel.setTamMessageRead(msg, msg.isNew)"
            >
              {{ msg.isNew ? "Als gehört markieren" : "Als neu markieren" }}
            </button>

            <template v-if="confirmDeleteKey === msgKey(msg)">
              <button
                type="button"
                class="small primary"
                :disabled="tel.tamActionKey === msgKey(msg)"
                @click="confirmAndDelete(msg)"
              >
                Endgültig löschen
              </button>
              <button
                type="button"
                class="small"
                @click="confirmDeleteKey = null"
              >
                Abbrechen
              </button>
            </template>
            <button
              v-else
              type="button"
              class="small"
              :disabled="tel.tamActionKey === msgKey(msg)"
              @click="confirmDeleteKey = msgKey(msg)"
            >
              Löschen
            </button>
          </div>

          <div
            v-if="tel.playingKey === msgKey(msg) && tel.playingAudioUrl"
            style="margin-top: 0.75rem"
          >
            <audio
              :ref="bindTamAudio"
              :src="tel.playingAudioUrl"
              controls
              style="width: 100%"
              @volumechange="onAudioVolumeChange"
            ></audio>
          </div>
        </article>
      </div>
    </section>

    <!-- Tab 3: Phonebook -->
    <section v-else class="panel">
      <div v-if="tel.contactsError" class="notice error" role="alert">
        {{ tel.contactsError }}
      </div>

      <div class="toolbar">
        <input
          v-model="contactSearch"
          type="search"
          aria-label="Telefonbuch durchsuchen"
          placeholder="Kontakt oder Rufnummer suchen..."
        />
      </div>

      <p v-if="tel.contactsLoading && tel.contacts.length === 0" class="empty-state" role="status">
        Telefonbuch wird geladen...
      </p>

      <p v-else-if="filteredContacts.length === 0" class="empty-state">
        Keine Kontakte gefunden.
      </p>

      <div v-else class="table-wrap">
        <table class="data-table">
          <thead>
            <tr>
              <th>Name</th>
              <th>Rufnummern</th>
              <th>Telefonbuch</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(contact, idx) in filteredContacts" :key="`${contact.name}-${idx}`">
              <td><strong>{{ contact.name }}</strong></td>
              <td class="tabular">
                <div
                  v-for="(num, nIdx) in contact.numbers"
                  :key="nIdx"
                  class="actions"
                  style="align-items: center; margin-bottom: 0.25rem"
                >
                  <span>
                    {{ num.number }}
                    <span class="field-hint">({{ numberTypeLabel(num.numberType) }})</span>
                  </span>
                  <button
                    type="button"
                    class="small"
                    @click="tel.dialNumber(num.number)"
                  >
                    Anrufen
                  </button>
                </div>
              </td>
              <td>{{ contact.phonebookName }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>
  </div>
</template>
