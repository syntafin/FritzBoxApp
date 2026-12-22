import { defineStore } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "../api/backend";

export interface LoadedSettings {
  host: string;
  username: string;
  useHttps: boolean;
  acceptInvalidCerts: boolean;
  minimizeToTray: boolean;
  desktopNotifications: boolean;
  collectorUrl: string;
  collectorToken: string;
  serverProxyLive: boolean;
  dialerMode: "uri" | "executable";
  dialerScheme: "tel" | "sip" | "callto";
  dialerExePath: string;
  startAsAdmin: boolean;
  hasStoredPassword: boolean;
}

export interface CollectorHealth {
  ok: boolean;
  version: string;
  fritzHost: string;
}

export interface DeviceInfo {
  modelName: string;
  softwareVersion: string;
  serialNumber: string | null;
  uptimeSeconds: number | null;
}

export interface Tr064TestResult {
  ok: boolean;
  deviceInfo: DeviceInfo | null;
  error: string | null;
}

export interface AhaTestResult {
  ok: boolean;
  authMode: string | null;
  deviceCount: number | null;
  error: string | null;
}

export interface ConnectionTestReport {
  tr064: Tr064TestResult;
  aha: AhaTestResult;
}

export const useConnectionStore = defineStore("connection", {
  state: () => ({
    host: "fritz.box",
    username: "",
    password: "",
    useHttps: true,
    acceptInvalidCerts: true,
    minimizeToTray: true,
    desktopNotifications: true,
    collectorUrl: "",
    collectorToken: "",
    serverProxyLive: true,
    dialerMode: "uri" as "uri" | "executable",
    dialerScheme: "tel" as "tel" | "sip" | "callto",
    dialerExePath: "",
    collectorTesting: false,
    collectorTestResult: null as { ok: boolean; message: string } | null,
    autostartEnabled: false,
    autostartBusy: false,
    startAsAdmin: false,
    startAsAdminBusy: false,
    hasStoredPassword: false,

    loadingSettings: false,
    saving: false,
    testing: false,
    saveMessage: null as string | null,
    errorMessage: null as string | null,
    testReport: null as ConnectionTestReport | null,
  }),

  actions: {
    async loadSettings() {
      if (!isTauriRuntime()) {
        return;
      }
      this.loadingSettings = true;
      this.errorMessage = null;
      try {
        const loaded = await invoke<LoadedSettings>("load_connection_settings");
        this.host = loaded.host;
        this.username = loaded.username;
        this.useHttps = loaded.useHttps ?? true;
        this.acceptInvalidCerts = loaded.acceptInvalidCerts;
        this.minimizeToTray = loaded.minimizeToTray;
        this.desktopNotifications = loaded.desktopNotifications;
        this.collectorUrl = loaded.collectorUrl || "";
        this.collectorToken = loaded.collectorToken || "";
        this.serverProxyLive = loaded.serverProxyLive ?? true;
        this.dialerMode = loaded.dialerMode === "executable" ? "executable" : "uri";
        this.dialerScheme =
          loaded.dialerScheme === "sip" || loaded.dialerScheme === "callto"
            ? loaded.dialerScheme
            : "tel";
        this.dialerExePath = loaded.dialerExePath || "";
        this.startAsAdmin = Boolean(loaded.startAsAdmin);
        this.hasStoredPassword = loaded.hasStoredPassword;
        try {
          this.autostartEnabled = await invoke<boolean>("get_autostart_enabled");
        } catch {
          this.autostartEnabled = false;
        }
      } catch (err) {
        this.errorMessage = String(err);
      } finally {
        this.loadingSettings = false;
      }
    },

    async saveSettings() {
      this.saving = true;
      this.saveMessage = null;
      this.errorMessage = null;
      try {
        const saved = await invoke<LoadedSettings>("save_connection_settings", {
          payload: {
            host: this.host,
            username: this.username,
            password: this.password,
            useHttps: this.useHttps,
            acceptInvalidCerts: this.acceptInvalidCerts,
            minimizeToTray: this.minimizeToTray,
            desktopNotifications: this.desktopNotifications,
            collectorUrl: this.collectorUrl,
            collectorToken: this.collectorToken,
            serverProxyLive: this.serverProxyLive,
            dialerMode: this.dialerMode,
            dialerScheme: this.dialerScheme,
            dialerExePath: this.dialerExePath,
            startAsAdmin: this.startAsAdmin,
          },
        });
        this.host = saved.host;
        this.username = saved.username;
        this.useHttps = saved.useHttps ?? true;
        this.acceptInvalidCerts = saved.acceptInvalidCerts;
        this.minimizeToTray = saved.minimizeToTray;
        this.desktopNotifications = saved.desktopNotifications;
        this.collectorUrl = saved.collectorUrl || "";
        this.collectorToken = saved.collectorToken || "";
        this.serverProxyLive = saved.serverProxyLive ?? true;
        this.dialerMode = saved.dialerMode === "executable" ? "executable" : "uri";
        this.dialerScheme =
          saved.dialerScheme === "sip" || saved.dialerScheme === "callto"
            ? saved.dialerScheme
            : "tel";
        this.dialerExePath = saved.dialerExePath || "";
        this.startAsAdmin = Boolean(saved.startAsAdmin);
        this.hasStoredPassword = saved.hasStoredPassword;
        this.password = "";
        this.saveMessage = "Connection settings saved (password stored in Windows Credential Manager).";
      } catch (err) {
        this.errorMessage = String(err);
      } finally {
        this.saving = false;
      }
    },

    async clearPassword() {
      this.errorMessage = null;
      this.saveMessage = null;
      try {
        await invoke("clear_stored_password");
        this.hasStoredPassword = false;
        this.password = "";
        this.saveMessage = "Saved password removed from Windows Credential Manager.";
      } catch (err) {
        this.errorMessage = String(err);
      }
    },

    async runConnectionTest() {
      this.testing = true;
      this.errorMessage = null;
      try {
        this.testReport = await invoke<ConnectionTestReport>("test_fritz_connection", {
          payload: {
            host: this.host,
            username: this.username,
            password: this.password,
            useHttps: this.useHttps,
            acceptInvalidCerts: this.acceptInvalidCerts,
            minimizeToTray: this.minimizeToTray,
            desktopNotifications: this.desktopNotifications,
          },
        });
      } catch (err) {
        this.errorMessage = String(err);
        this.testReport = null;
      } finally {
        this.testing = false;
      }
    },

    async sendTestNotification() {
      this.errorMessage = null;
      this.saveMessage = null;
      try {
        await invoke("send_test_notification");
        this.saveMessage = "Test notification sent to Windows.";
      } catch (err) {
        this.errorMessage = String(err);
      }
    },

    async toggleAutostart(enabled: boolean) {
      this.autostartBusy = true;
      this.errorMessage = null;
      try {
        this.autostartEnabled = await invoke<boolean>("set_autostart_enabled", {
          enabled,
        });
        this.saveMessage = this.autostartEnabled
          ? "Windows startup enabled."
          : "Windows startup disabled.";
      } catch (err) {
        this.errorMessage = String(err);
      } finally {
        this.autostartBusy = false;
      }
    },

    async toggleStartAsAdmin(enabled: boolean) {
      this.startAsAdminBusy = true;
      this.errorMessage = null;
      try {
        this.startAsAdmin = await invoke<boolean>("set_start_as_admin", {
          enabled,
        });
        this.saveMessage = this.startAsAdmin
          ? "FritzBoxApp startet künftig standardmäßig als Administrator."
          : "Standardmäßiger Administrator-Start deaktiviert.";
      } catch (err) {
        this.errorMessage = String(err);
      } finally {
        this.startAsAdminBusy = false;
      }
    },

    async testCollectorServer() {
      this.collectorTesting = true;
      this.collectorTestResult = null;
      try {
        const res = await invoke<CollectorHealth>("test_collector_server", {
          url: this.collectorUrl,
          token: this.collectorToken,
        });
        this.collectorTestResult = {
          ok: true,
          message: `NAS-Server erreichbar (v${res.version}, FRITZ!Box: ${res.fritzHost}).`,
        };
      } catch (err) {
        this.collectorTestResult = {
          ok: false,
          message: String(err),
        };
      } finally {
        this.collectorTesting = false;
      }
    },
  },
});
