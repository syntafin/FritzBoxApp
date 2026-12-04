import { defineStore } from "pinia";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { callBackend, listenBackend } from "../api/backend";

export interface CallEntry {
  id: string;
  callType: string;
  caller: string;
  called: string;
  name: string;
  device: string;
  date: string;
  duration: string;
}

export interface PhoneNumber {
  number: string;
  numberType: string;
}

export interface PhonebookContact {
  phonebookName: string;
  name: string;
  numbers: PhoneNumber[];
}

export interface TamInfo {
  index: number;
  name: string;
  enabled: boolean;
}

export interface TamMessage {
  tamIndex: number;
  messageIndex: number;
  caller: string;
  called: string;
  name: string;
  date: string;
  duration: string;
  isNew: boolean;
  path: string;
}

export interface TamOverview {
  tams: TamInfo[];
  messages: TamMessage[];
}

export interface CallMonitorStatus {
  connected: boolean;
  host: string;
  lastError: string | null;
}

export interface CallMonitorEvent {
  timestamp: string;
  kind: "ring" | "call" | "connect" | "disconnect";
  connectionId: string;
  caller: string | null;
  called: string | null;
  extension: string | null;
  durationSeconds: number | null;
}

export interface ActiveCall {
  connectionId: string;
  direction: "incoming" | "outgoing";
  state: "ringing" | "connected";
  remoteNumber: string;
  localNumber: string;
  startedAt: string;
}

let unlistenEvent: UnlistenFn | null = null;
let unlistenStatus: UnlistenFn | null = null;

function normalizePhone(num: string): string {
  return num.replace(/[^0-9+]/g, "");
}

export const useTelephonyStore = defineStore("telephony", {
  state: () => ({
    calls: [] as CallEntry[],
    callsLoading: false,
    callsError: null as string | null,

    contacts: [] as PhonebookContact[],
    contactsLoading: false,
    contactsError: null as string | null,

    tams: [] as TamInfo[],
    tamMessages: [] as TamMessage[],
    tamLoading: false,
    tamError: null as string | null,

    playingKey: null as string | null,
    playingAudioUrl: null as string | null,
    audioLoadingKey: null as string | null,
    tamActionKey: null as string | null,
    tamBulkBusy: false,
    blockingNumber: null as string | null,
    blockStatus: null as { ok: boolean; message: string } | null,
    dialStatus: null as { ok: boolean; message: string } | null,

    callmonitorStatus: {
      connected: false,
      host: "",
      lastError: null,
    } as CallMonitorStatus,
    activeCalls: [] as ActiveCall[],
  }),

  getters: {
    unreadTamCount(state): number {
      return state.tamMessages.filter((m) => m.isNew).length;
    },
  },

  actions: {
    resolveContactName(phoneNumber: string): string | null {
      const target = normalizePhone(phoneNumber);
      if (!target) return null;
      for (const contact of this.contacts) {
        for (const num of contact.numbers) {
          const cand = normalizePhone(num.number);
          if (cand && (cand === target || cand.endsWith(target) || target.endsWith(cand))) {
            return contact.name;
          }
        }
      }
      return null;
    },

    async startCallMonitorListeners() {
      if (!unlistenStatus) {
        unlistenStatus = await listenBackend<CallMonitorStatus>("callmonitor-status", (payload) => {
          this.callmonitorStatus = payload;
        });
      }
      if (!unlistenEvent) {
        unlistenEvent = await listenBackend<CallMonitorEvent>("callmonitor-event", (payload) => {
          this.handleCallMonitorEvent(payload);
        });
      }
      try {
        this.callmonitorStatus = await callBackend<CallMonitorStatus>("get_callmonitor_status");
      } catch {
        // Status will arrive via event stream
      }
    },

    handleCallMonitorEvent(ev: CallMonitorEvent) {
      if (ev.kind === "ring") {
        const existing = this.activeCalls.find((c) => c.connectionId === ev.connectionId);
        if (!existing) {
          this.activeCalls.unshift({
            connectionId: ev.connectionId,
            direction: "incoming",
            state: "ringing",
            remoteNumber: ev.caller || "Unbekannt",
            localNumber: ev.called || "",
            startedAt: ev.timestamp,
          });
        }
      } else if (ev.kind === "call") {
        const existing = this.activeCalls.find((c) => c.connectionId === ev.connectionId);
        if (!existing) {
          this.activeCalls.unshift({
            connectionId: ev.connectionId,
            direction: "outgoing",
            state: "ringing",
            remoteNumber: ev.called || "Unbekannt",
            localNumber: ev.caller || "",
            startedAt: ev.timestamp,
          });
        }
      } else if (ev.kind === "connect") {
        const existing = this.activeCalls.find((c) => c.connectionId === ev.connectionId);
        if (existing) {
          existing.state = "connected";
        }
      } else if (ev.kind === "disconnect") {
        this.activeCalls = this.activeCalls.filter((c) => c.connectionId !== ev.connectionId);
        // Refresh call list shortly after a call ends.
        setTimeout(() => {
          this.fetchCalls();
        }, 1500);
      }
    },

    async fetchCalls() {
      this.callsLoading = true;
      this.callsError = null;
      try {
        this.calls = await callBackend<CallEntry[]>("get_call_list");
      } catch (err) {
        this.callsError = String(err);
      } finally {
        this.callsLoading = false;
      }
    },

    async fetchContacts() {
      this.contactsLoading = true;
      this.contactsError = null;
      try {
        this.contacts = await callBackend<PhonebookContact[]>("get_phonebook_contacts");
      } catch (err) {
        this.contactsError = String(err);
      } finally {
        this.contactsLoading = false;
      }
    },

    async fetchTam() {
      this.tamLoading = true;
      this.tamError = null;
      try {
        const overview = await callBackend<TamOverview>("get_tam_overview");
        this.tams = overview.tams;
        this.tamMessages = overview.messages;
      } catch (err) {
        this.tamError = String(err);
      } finally {
        this.tamLoading = false;
      }
    },

    async playTamMessage(msg: TamMessage) {
      const key = `${msg.tamIndex}:${msg.messageIndex}`;
      if (this.playingKey === key) {
        this.playingKey = null;
        this.playingAudioUrl = null;
        return;
      }

      this.audioLoadingKey = key;
      this.tamError = null;
      try {
        const dataUrl = await callBackend<string>("get_tam_message_audio", {
          path: msg.path,
        });
        this.playingKey = key;
        this.playingAudioUrl = dataUrl;

        if (msg.isNew) {
          await this.setTamMessageRead(msg, true);
        }
      } catch (err) {
        this.tamError = `Nachricht konnte nicht geladen werden: ${String(err)}`;
      } finally {
        this.audioLoadingKey = null;
      }
    },

    async setTamMessageRead(msg: TamMessage, markedAsRead: boolean) {
      const key = `${msg.tamIndex}:${msg.messageIndex}`;
      this.tamActionKey = key;
      this.tamError = null;
      try {
        await callBackend("mark_tam_message", {
          tamIndex: msg.tamIndex,
          messageIndex: msg.messageIndex,
          markedAsRead,
        });
        msg.isNew = !markedAsRead;
      } catch (err) {
        this.tamError = `Status konnte nicht geändert werden: ${String(err)}`;
      } finally {
        this.tamActionKey = null;
      }
    },

    async deleteTamMessage(msg: TamMessage) {
      const key = `${msg.tamIndex}:${msg.messageIndex}`;
      this.tamActionKey = key;
      this.tamError = null;
      try {
        await callBackend("delete_tam_message", {
          tamIndex: msg.tamIndex,
          messageIndex: msg.messageIndex,
        });
        if (this.playingKey === key) {
          this.playingKey = null;
          this.playingAudioUrl = null;
        }
        this.tamMessages = this.tamMessages.filter(
          (m) => !(m.tamIndex === msg.tamIndex && m.messageIndex === msg.messageIndex)
        );
      } catch (err) {
        this.tamError = `Nachricht konnte nicht gelöscht werden: ${String(err)}`;
      } finally {
        this.tamActionKey = null;
      }
    },

    async markAllTamRead() {
      const unread = this.tamMessages.filter((m) => m.isNew);
      if (unread.length === 0) return;
      this.tamBulkBusy = true;
      this.tamError = null;
      try {
        for (const msg of unread) {
          await callBackend("mark_tam_message", {
            tamIndex: msg.tamIndex,
            messageIndex: msg.messageIndex,
            markedAsRead: true,
          });
          msg.isNew = false;
        }
      } catch (err) {
        this.tamError = `Nicht alle Nachrichten konnten markiert werden: ${String(err)}`;
      } finally {
        this.tamBulkBusy = false;
      }
    },

    async deleteAllTamMessages() {
      if (this.tamMessages.length === 0) return;
      this.tamBulkBusy = true;
      this.tamError = null;
      try {
        // Delete from highest index downwards so indices stay stable on the FRITZ!Box.
        const sorted = [...this.tamMessages].sort(
          (a, b) => b.messageIndex - a.messageIndex
        );
        for (const msg of sorted) {
          await callBackend("delete_tam_message", {
            tamIndex: msg.tamIndex,
            messageIndex: msg.messageIndex,
          });
        }
        this.playingKey = null;
        this.playingAudioUrl = null;
        this.tamMessages = [];
      } catch (err) {
        this.tamError = `Nicht alle Nachrichten konnten gelöscht werden: ${String(err)}`;
        await this.fetchTam();
      } finally {
        this.tamBulkBusy = false;
      }
    },

    async blockPhoneNumber(number: string, label: string) {
      this.blockingNumber = number;
      this.blockStatus = null;
      try {
        await callBackend("block_phone_number", { number, label });
        this.blockStatus = {
          ok: true,
          message: `Rufnummer ${number} wurde zur FRITZ!Box-Rufsperre hinzugefügt.`,
        };
      } catch (err) {
        this.blockStatus = {
          ok: false,
          message: `Rufsperre fehlgeschlagen: ${String(err)}`,
        };
      } finally {
        this.blockingNumber = null;
      }
    },

    async dialNumber(number: string) {
      const cleaned = number.trim();
      if (!cleaned) return;
      this.dialStatus = null;
      try {
        const message = await callBackend<string>("dial_number", { number: cleaned });
        this.dialStatus = { ok: true, message };
      } catch (err) {
        this.dialStatus = {
          ok: false,
          message: `Anruf-Übergabe fehlgeschlagen: ${String(err)}`,
        };
      }
    },
  },
});
