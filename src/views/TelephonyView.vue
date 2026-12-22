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
      return "Incoming";
    case "missed":
      return "Missed";
    case "outgoing":
      return "Outgoing";
    case "active_incoming":
      return "Active (incoming)";
    case "active_outgoing":
      return "Active (outgoing)";
    case "rejected":
      return "Rejected";
    default:
      return "Unknown";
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
      return "Mobile";
    case "home":
      return "Home";
    case "work":
      return "Work";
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
        <h1>Telephony</h1>
        <p>Active calls, call history, voicemail, and phone book.</p>
      </div>
      <div class="actions">
        <span
          class="status-tag"
          :class="tel.callmonitorStatus.connected ? 'ok' : 'neutral'"
          :title="tel.callmonitorStatus.lastError || 'TCP port 1012 connected'"
        >
          {{ tel.callmonitorStatus.connected ? "Call monitoring active" : "Call monitoring inactive" }}
        </span>
        <button type="button" @click="refreshCurrentTab">Refresh</button>
      </div>
    </header>

    <!-- Live active calls from CallMonitor -->
    <section v-if="tel.activeCalls.length > 0" class="panel" aria-labelledby="live-calls-heading">
      <h2 id="live-calls-heading">Active calls</h2>
      <div class="form-grid" style="max-width: none">
        <div v-for="call in tel.activeCalls" :key="call.connectionId" class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.35rem">
            <strong>
              {{ tel.resolveContactName(call.remoteNumber) || call.remoteNumber }}
            </strong>
            <span class="status-tag" :class="call.state === 'connected' ? 'ok' : 'warn'">
              {{
                call.state === "connected"
                  ? "Connected"
                  : call.direction === "incoming"
                    ? "Ringing (incoming)"
                    : "Calling (outgoing)"
              }}
            </span>
          </div>
          <div class="field-hint tabular">
            Phone number: {{ call.remoteNumber }}
            <template v-if="call.localNumber"> · Line: {{ call.localNumber }}</template>
            · Started: {{ call.startedAt }}
          </div>
        </div>
      </div>
    </section>

    <div
      v-if="!tel.callmonitorStatus.connected && tel.callmonitorStatus.lastError"
      class="notice"
      role="status"
    >
      <strong>Active call notice:</strong> {{ tel.callmonitorStatus.lastError }}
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
        aria-label="Quick dial number"
        placeholder="Quick dial via SIP client (e.g. 030123456)..."
      />
      <button type="submit" class="primary" :disabled="!quickDialNumber.trim()">
        Call
      </button>
    </form>

    <!-- Sub-Navigation Tabs -->
    <div class="segment-group" role="tablist" aria-label="Telephony sections" style="margin-bottom: 1.25rem">
      <button
        type="button"
        role="tab"
        class="segment-btn"
        :class="{ active: activeTab === 'calls' }"
        :aria-selected="activeTab === 'calls'"
        @click="activeTab = 'calls'"
      >
        Call history ({{ tel.calls.length }})
      </button>
      <button
        type="button"
        role="tab"
        class="segment-btn"
        :class="{ active: activeTab === 'tam' }"
        :aria-selected="activeTab === 'tam'"
        @click="activeTab = 'tam'"
      >
        Voicemail ({{ tel.tamMessages.length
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
        Phone book ({{ tel.contacts.length }})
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
        <div>Could not load call history: {{ tel.callsError }}</div>
        <div class="notice-actions">
          <button type="button" class="small" @click="emit('open-connection')">
            Check connection
          </button>
        </div>
      </div>

      <div class="toolbar">
        <input
          v-model="callSearch"
          type="search"
          aria-label="Search call history"
          placeholder="Search by name, number, or device..."
        />
        <div class="segment-group" role="group" aria-label="Filter call type">
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'all' }"
            @click="callFilter = 'all'"
          >
            All
          </button>
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'incoming' }"
            @click="callFilter = 'incoming'"
          >
            Incoming
          </button>
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'missed' }"
            @click="callFilter = 'missed'"
          >
            Missed
          </button>
          <button
            type="button"
            class="segment-btn"
            :class="{ active: callFilter === 'outgoing' }"
            @click="callFilter = 'outgoing'"
          >
            Outgoing
          </button>
        </div>
      </div>

      <p v-if="tel.callsLoading && tel.calls.length === 0" class="empty-state" role="status">
        Loading call history from the FRITZ!Box...
      </p>

      <p v-else-if="filteredCalls.length === 0" class="empty-state">
        No calls match the current filter.
      </p>

      <div v-else class="table-wrap">
        <table class="data-table">
          <thead>
            <tr>
              <th>Typ</th>
              <th>Contact / phone number</th>
              <th>Datum</th>
              <th>Dauer</th>
              <th>Device</th>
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
                    "Unknown"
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
              <td>{{ call.device || "Not reported" }}</td>
              <td>
                <div class="actions">
                  <button
                    v-if="callRemoteNumber(call)"
                    type="button"
                    class="small primary"
                    @click="tel.dialNumber(callRemoteNumber(call))"
                  >
                    Call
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
                        Confirm block
                      </button>
                      <button
                        type="button"
                        class="small"
                        @click="confirmBlockNumber = null"
                      >
                        Cancel
                      </button>
                    </template>
                    <button
                      v-else
                      type="button"
                      class="small"
                      :disabled="tel.blockingNumber === call.caller"
                      @click="confirmBlockNumber = call.caller"
                    >
                      Block
                    </button>
                  </template>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- Tab 2: Answering machine (TAM) -->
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
            {{ tel.tamBulkBusy ? "Marking messages as heard..." : `Mark all as heard (${tel.unreadTamCount})` }}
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
              Delete all {{ tel.tamMessages.length }}
              {{ tel.tamMessages.length === 1 ? "message" : "messages" }}?
            </button>
            <button
              type="button"
              class="small"
              :disabled="tel.tamBulkBusy"
              @click="confirmDeleteAllTam = false"
            >
              Cancel
            </button>
          </template>
          <button
            v-else
            type="button"
            class="small"
            :disabled="tel.tamBulkBusy"
            @click="confirmDeleteAllTam = true"
          >
            Delete all
          </button>
        </div>

        <label class="volume-control" for="tam-volume">
          <span>Volume</span>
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
        Loading voicemail messages...
      </p>

      <p v-else-if="tel.tamMessages.length === 0" class="empty-state">
        No voicemail messages.
      </p>

      <div v-else class="form-grid" style="max-width: none">
        <article v-for="msg in tel.tamMessages" :key="msgKey(msg)" class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.4rem">
            <div>
              <strong>{{ msg.name || msg.caller || "Unknown caller" }}</strong>
              <span
                v-if="msg.name && msg.caller"
                class="field-hint tabular"
                style="margin-left: 0.5rem"
              >
                {{ msg.caller }}
              </span>
            </div>
            <span class="status-tag" :class="msg.isNew ? 'warn' : 'neutral'">
              {{ msg.isNew ? "New" : "Heard" }}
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
              <template v-if="tel.audioLoadingKey === msgKey(msg)">Loading audio...</template>
              <template v-else-if="tel.playingKey === msgKey(msg)">Close player</template>
              <template v-else>Listen</template>
            </button>

            <button
              v-if="msg.caller"
              type="button"
              class="small"
              @click="tel.dialNumber(msg.caller)"
            >
              Call back
            </button>

            <button
              type="button"
              class="small"
              :disabled="tel.tamActionKey === msgKey(msg)"
              @click="tel.setTamMessageRead(msg, msg.isNew)"
            >
              {{ msg.isNew ? "Mark as heard" : "Mark as new" }}
            </button>

            <template v-if="confirmDeleteKey === msgKey(msg)">
              <button
                type="button"
                class="small primary"
                :disabled="tel.tamActionKey === msgKey(msg)"
                @click="confirmAndDelete(msg)"
              >
                Delete permanently
              </button>
              <button
                type="button"
                class="small"
                @click="confirmDeleteKey = null"
              >
                Cancel
              </button>
            </template>
            <button
              v-else
              type="button"
              class="small"
              :disabled="tel.tamActionKey === msgKey(msg)"
              @click="confirmDeleteKey = msgKey(msg)"
            >
              Delete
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
          aria-label="Search phone book"
          placeholder="Search by contact or phone number..."
        />
      </div>

      <p v-if="tel.contactsLoading && tel.contacts.length === 0" class="empty-state" role="status">
        Loading phone book...
      </p>

      <p v-else-if="filteredContacts.length === 0" class="empty-state">
        No contacts found.
      </p>

      <div v-else class="table-wrap">
        <table class="data-table">
          <thead>
            <tr>
              <th>Name</th>
              <th>Phone numbers</th>
              <th>Phone book</th>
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
                    Call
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
