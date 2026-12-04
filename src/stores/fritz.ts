import { defineStore } from "pinia";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { callBackend, listenBackend } from "../api/backend";

export interface InternetStatus {
  connected: boolean;
  connectionStatus: string;
  connectionType: string;
  externalIp: string | null;
  externalIpv6: string | null;
  ipv6Prefix: string | null;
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
  disallowed: boolean;
  meshParent: string | null;
  wifiBand: string | null;
  rxSpeedMbps: number | null;
  txSpeedMbps: number | null;
}

export interface DevicePresence {
  mac: string;
  name: string;
  ipAddress: string;
  firstSeenTs: number;
  lastSeenTs: number;
  totalOnlineSecs: number;
  isActive: boolean;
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

export interface VolumePoint {
  timestampSec: number;
  downBytes: number;
  upBytes: number;
}

export interface VolumeHistoryResponse {
  range: HistoryRange;
  points: VolumePoint[];
  totalDownBytes: number;
  totalUpBytes: number;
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
  hasThermostat: boolean;
  targetTempCelsius: number | null;
  batteryPercent: number | null;
  batteryLow: boolean;
}

export interface SmartHomeHistoryPoint {
  timestampSec: number;
  avgTempC: number | null;
  avgPowerW: number | null;
  maxPowerW: number | null;
}

export interface DslLineInfo {
  status: string;
  downstreamCurrKbps: number;
  upstreamCurrKbps: number;
  downstreamMaxKbps: number;
  upstreamMaxKbps: number;
  downstreamSnrDb: number | null;
  upstreamSnrDb: number | null;
  downstreamAttenuationDb: number | null;
  upstreamAttenuationDb: number | null;
  crcErrors: number | null;
  fecErrors: number | null;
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

    volumeRange: "day" as HistoryRange,
    volumeData: null as VolumeHistoryResponse | null,
    volumeLoading: false,
    volumeError: null as string | null,

    hosts: [] as NetworkHost[],
    hostsLoading: false,
    hostsError: null as string | null,
    wolStatus: null as { mac: string; ok: boolean; message: string } | null,
    hostActionIp: null as string | null,
    devicePresence: [] as DevicePresence[],
    reconnectBusy: false,
    reconnectMessage: null as { ok: boolean; text: string } | null,

    system: null as SystemStatus | null,
    systemLoading: false,
    systemError: null as string | null,

    smartDevices: [] as SmartHomeDevice[],
    smartLoading: false,
    smartError: null as string | null,
    switchingAin: null as string | null,
    smartHistoryPoints: [] as SmartHomeHistoryPoint[],
    smartHistoryLoading: false,
    dslInfo: null as DslLineInfo | null,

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
        unlistenThroughput = await listenBackend<ThroughputSample>(
          "throughput-sample",
          (payload) => {
            this.pushSample(payload);
            this.throughputError = null;
          }
        );
      }
      try {
        const sample = await callBackend<ThroughputSample>("get_throughput_sample");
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
        this.internet = await callBackend<InternetStatus>("get_internet_status");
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
        this.hosts = await callBackend<NetworkHost[]>("get_network_hosts");
      } catch (err) {
        this.hostsError = String(err);
      } finally {
        this.hostsLoading = false;
      }
    },

    async wakeHost(macAddress: string, name: string) {
      this.wolStatus = null;
      try {
        await callBackend("wake_on_lan", { macAddress });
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

    async fetchDevicePresence() {
      try {
        this.devicePresence = await callBackend<DevicePresence[]>("get_device_presence");
      } catch {
        // Presence is optional local telemetry
      }
    },

    async toggleHostWanAccess(ipAddress: string, disallow: boolean, name: string) {
      this.hostActionIp = ipAddress;
      this.wolStatus = null;
      try {
        await callBackend("set_host_wan_access", { ipAddress, disallow });
        const host = this.hosts.find((h) => h.ipAddress === ipAddress);
        if (host) {
          host.disallowed = disallow;
        }
        this.wolStatus = {
          mac: ipAddress,
          ok: true,
          message: disallow
            ? `Internetzugang für ${name} (${ipAddress}) wurde gesperrt.`
            : `Internetzugang für ${name} (${ipAddress}) wurde wieder freigegeben.`,
        };
      } catch (err) {
        this.wolStatus = {
          mac: ipAddress,
          ok: false,
          message: `Internetsperre fehlgeschlagen: ${String(err)}`,
        };
      } finally {
        this.hostActionIp = null;
      }
    },

    async reconnectInternet() {
      this.reconnectBusy = true;
      this.reconnectMessage = null;
      try {
        await callBackend("reconnect_internet");
        this.reconnectMessage = {
          ok: true,
          text: "Reconnect ausgelöst. Die FRITZ!Box baut die Verbindung neu auf...",
        };
        setTimeout(() => {
          this.fetchInternet();
        }, 4000);
      } catch (err) {
        this.reconnectMessage = {
          ok: false,
          text: `Reconnect fehlgeschlagen: ${String(err)}`,
        };
      } finally {
        this.reconnectBusy = false;
      }
    },

    async fetchSystem() {
      this.systemLoading = true;
      this.systemError = null;
      try {
        this.system = await callBackend<SystemStatus>("get_system_status");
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
        this.historyData = await callBackend<HistoryResponse>(
          "get_throughput_history",
          { range: this.historyRange }
        );
      } catch (err) {
        this.historyError = String(err);
      } finally {
        this.historyLoading = false;
      }
    },

    async fetchVolumeHistory(range?: HistoryRange) {
      if (range) {
        this.volumeRange = range;
      }
      this.volumeLoading = true;
      this.volumeError = null;
      try {
        this.volumeData = await callBackend<VolumeHistoryResponse>(
          "get_volume_history",
          { range: this.volumeRange }
        );
      } catch (err) {
        this.volumeError = String(err);
      } finally {
        this.volumeLoading = false;
      }
    },

    async fetchSmartHome() {
      this.smartLoading = true;
      this.smartError = null;
      try {
        this.smartDevices = await callBackend<SmartHomeDevice[]>(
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
        const resultingState = await callBackend<boolean>("set_smart_home_switch", {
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

    async setSmartTargetTemp(ain: string, tempCelsius: number) {
      this.switchingAin = ain;
      this.smartError = null;
      try {
        const effective = await callBackend<number>("set_smart_home_target_temp", {
          ain,
          tempCelsius,
        });
        const device = this.smartDevices.find((d) => d.ain === ain);
        if (device) {
          device.targetTempCelsius = effective >= 8.0 ? effective : null;
        }
      } catch (err) {
        this.smartError = `Solltemperatur konnte nicht gesetzt werden: ${String(err)}`;
      } finally {
        this.switchingAin = null;
      }
    },

    async fetchSmartHomeHistory(ain: string, range: HistoryRange) {
      this.smartHistoryLoading = true;
      try {
        this.smartHistoryPoints = await callBackend<SmartHomeHistoryPoint[]>(
          "get_smart_home_history",
          { ain, range }
        );
      } catch {
        this.smartHistoryPoints = [];
      } finally {
        this.smartHistoryLoading = false;
      }
    },

    async fetchDslInfo() {
      try {
        this.dslInfo = await callBackend<DslLineInfo | null>("get_dsl_line_info");
      } catch {
        this.dslInfo = null;
      }
    },

    async fetchWlanNetworks() {
      this.wlanLoading = true;
      this.wlanError = null;
      try {
        this.wlanNetworks = await callBackend<WlanNetworkView[]>("get_wlan_networks");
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
        this.wlanNetworks = await callBackend<WlanNetworkView[]>("set_wlan_enabled", {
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
        this.deviceLog = await callBackend<DeviceLogEntry[]>("get_device_log");
      } catch (err) {
        this.deviceLogError = String(err);
      } finally {
        this.deviceLogLoading = false;
      }
    },
  },
});
