import { defineStore } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface InternetStatus {
  connected: boolean;
  connectionStatus: string;
  connectionType: string;
  externalIp: string | null;
  uptimeSeconds: number | null;
  accessType: string | null;
  physicalLinkStatus: string | null;
  maxDownstreamBps: number | null;
  maxUpstreamBps: number | null;
}

export interface ThroughputSample {
  timestampMs: number;
  downstreamBytesPerSec: number;
  upstreamBytesPerSec: number;
  totalBytesReceived: number | null;
  totalBytesSent: number | null;
}

export interface NetworkHost {
  name: string;
  ipAddress: string;
  macAddress: string;
  active: boolean;
  interfaceType: string;
  speedMbps: number | null;
  isGuest: boolean;
}

export interface DeviceInfo {
  modelName: string;
  softwareVersion: string;
  serialNumber: string | null;
  uptimeSeconds: number | null;
}

export interface UpdateInfo {
  upgradeAvailable: boolean;
  availableVersion: string | null;
  infoUrl: string | null;
  updateState: string | null;
}

export interface SystemStatus {
  deviceInfo: DeviceInfo;
  updateInfo: UpdateInfo;
}

export type HistoryRange = "day" | "week" | "month" | "threeMonths" | "year";

export interface HistoryPoint {
  timestampSec: number;
  downAvgBps: number;
  downMaxBps: number;
  upAvgBps: number;
  upMaxBps: number;
}

export interface HistoryResponse {
  range: HistoryRange;
  points: HistoryPoint[];
  avgDownBps: number;
  peakDownBps: number;
  avgUpBps: number;
  peakUpBps: number;
  totalSamples: number;
}

export interface SmartHomeDevice {
  ain: string;
  name: string;
  productName: string;
  manufacturer: string;
  present: boolean;
  hasSwitch: boolean;
  switchOn: boolean | null;
  switchLocked: boolean;
  temperatureCelsius: number | null;
  powerWatts: number | null;
  energyKwh: number | null;
  voltageVolts: number | null;
  targetTempCelsius: number | null;
  batteryPercent: number | null;
  batteryLow: boolean;
}

export interface WlanNetworkInfo {
  serviceIndex: number;
  label: string;
  isGuest: boolean;
  enabled: boolean;
  ssid: string;
  channel: string | null;
  passphrase: string | null;
  wifiQrPayload: string | null;
}

export interface WlanNetworkView {
  info: WlanNetworkInfo;
  qrSvg: string | null;
}

export interface DeviceLogEntry {
  timestamp: string;
  message: string;
}

const MAX_LIVE_SAMPLES = 60;
let unlistenThroughput: UnlistenFn | null = null;

export const useFritzStore = defineStore("fritz", {
  state: () => ({
    internet: null as InternetStatus | null,
    internetLoading: false,
    internetError: null as string | null,

    throughputHistory: [] as ThroughputSample[],
    throughputError: null as string | null,

    historyRange: "day" as HistoryRange,
    historyData: null as HistoryResponse | null,
    historyLoading: false,
    historyError: null as string | null,

    hosts: [] as NetworkHost[],
    hostsLoading: false,
    hostsError: null as string | null,
    wolStatus: null as { mac: string; ok: boolean; message: string } | null,

    system: null as SystemStatus | null,
    systemLoading: false,
    systemError: null as string | null,

    smartDevices: [] as SmartHomeDevice[],
    smartLoading: false,
    smartError: null as string | null,
    switchingAin: null as string | null,

    wlanNetworks: [] as WlanNetworkView[],
    wlanLoading: false,
    wlanSwitchingIndex: null as number | null,
    wlanError: null as string | null,

    deviceLog: [] as DeviceLogEntry[],
    deviceLogLoading: false,
    deviceLogError: null as string | null,
  }),

  getters: {
    latestThroughput(state): ThroughputSample | null {
      return state.throughputHistory.length > 0
        ? state.throughputHistory[state.throughputHistory.length - 1]
        : null;
    },
    activeHostCount(state): number {
      return state.hosts.filter((h) => h.active).length;
    },
  },

  actions: {
    async startLiveThroughput() {
      if (!unlistenThroughput) {
        unlistenThroughput = await listen<ThroughputSample>(
          "throughput-sample",
          (event) => {
            this.pushSample(event.payload);
            this.throughputError = null;
          }
        );
      }
      try {
        const sample = await invoke<ThroughputSample>("get_throughput_sample");
        this.pushSample(sample);
        this.throughputError = null;
      } catch (err) {
        this.throughputError = String(err);
      }
    },

    pushSample(sample: ThroughputSample) {
      this.throughputHistory.push(sample);
      if (this.throughputHistory.length > MAX_LIVE_SAMPLES) {
        this.throughputHistory.splice(
          0,
          this.throughputHistory.length - MAX_LIVE_SAMPLES
        );
      }
    },

    async fetchInternet() {
      this.internetLoading = true;
      this.internetError = null;
      try {
        this.internet = await invoke<InternetStatus>("get_internet_status");
      } catch (err) {
        this.internetError = String(err);
      } finally {
        this.internetLoading = false;
      }
    },

    async fetchHosts() {
      this.hostsLoading = true;
      this.hostsError = null;
      try {
        this.hosts = await invoke<NetworkHost[]>("get_network_hosts");
      } catch (err) {
        this.hostsError = String(err);
      } finally {
        this.hostsLoading = false;
      }
    },

    async wakeHost(macAddress: string, name: string) {
      this.wolStatus = null;
      try {
        await invoke("wake_on_lan", { macAddress });
        this.wolStatus = {
          mac: macAddress,
          ok: true,
          message: `Wake-on-LAN-Signal an ${name} (${macAddress}) gesendet.`,
        };
      } catch (err) {
        this.wolStatus = {
          mac: macAddress,
          ok: false,
          message: `Wake-on-LAN fehlgeschlagen: ${String(err)}`,
        };
      }
    },

    async fetchSystem() {
      this.systemLoading = true;
      this.systemError = null;
      try {
        this.system = await invoke<SystemStatus>("get_system_status");
      } catch (err) {
        this.systemError = String(err);
      } finally {
        this.systemLoading = false;
      }
    },

    async fetchThroughputHistory(range?: HistoryRange) {
      if (range) {
        this.historyRange = range;
      }
      this.historyLoading = true;
      this.historyError = null;
      try {
        this.historyData = await invoke<HistoryResponse>(
          "get_throughput_history",
          { range: this.historyRange }
        );
      } catch (err) {
        this.historyError = String(err);
      } finally {
        this.historyLoading = false;
      }
    },

    async fetchSmartHome() {
      this.smartLoading = true;
      this.smartError = null;
      try {
        this.smartDevices = await invoke<SmartHomeDevice[]>(
          "get_smart_home_devices"
        );
      } catch (err) {
        this.smartError = String(err);
      } finally {
        this.smartLoading = false;
      }
    },

    async toggleSmartSwitch(ain: string, turnOn: boolean) {
      this.switchingAin = ain;
      this.smartError = null;
      try {
        const resultingState = await invoke<boolean>("set_smart_home_switch", {
          ain,
          turnOn,
        });
        const device = this.smartDevices.find((d) => d.ain === ain);
        if (device) {
          device.switchOn = resultingState;
        }
        // Refresh full list shortly after to update power readings.
        setTimeout(() => {
          this.fetchSmartHome();
        }, 900);
      } catch (err) {
        this.smartError = String(err);
      } finally {
        this.switchingAin = null;
      }
    },

    async fetchWlanNetworks() {
      this.wlanLoading = true;
      this.wlanError = null;
      try {
        this.wlanNetworks = await invoke<WlanNetworkView[]>("get_wlan_networks");
      } catch (err) {
        this.wlanError = String(err);
      } finally {
        this.wlanLoading = false;
      }
    },

    async toggleWlan(serviceIndex: number, enabled: boolean) {
      this.wlanSwitchingIndex = serviceIndex;
      this.wlanError = null;
      try {
        this.wlanNetworks = await invoke<WlanNetworkView[]>("set_wlan_enabled", {
          serviceIndex,
          enabled,
        });
      } catch (err) {
        this.wlanError = String(err);
      } finally {
        this.wlanSwitchingIndex = null;
      }
    },

    async fetchDeviceLog() {
      this.deviceLogLoading = true;
      this.deviceLogError = null;
      try {
        this.deviceLog = await invoke<DeviceLogEntry[]>("get_device_log");
      } catch (err) {
        this.deviceLogError = String(err);
      } finally {
        this.deviceLogLoading = false;
      }
    },
  },
});
