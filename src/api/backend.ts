import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type UnlistenFn } from "@tauri-apps/api/event";

const WEB_TOKEN_KEY = "fritzbox_web_api_token";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function getWebToken(): string {
  try {
    return localStorage.getItem(WEB_TOKEN_KEY) || "";
  } catch {
    return "";
  }
}

export function setWebToken(token: string) {
  try {
    const trimmed = token.trim();
    if (trimmed) {
      localStorage.setItem(WEB_TOKEN_KEY, trimmed);
    } else {
      localStorage.removeItem(WEB_TOKEN_KEY);
    }
  } catch {
    // Ignore storage errors in restricted contexts
  }
  resetEventSource();
}

export function clearWebToken() {
  setWebToken("");
}

export interface WebHealthStatus {
  ok: boolean;
  authRequired: boolean;
  fritzHost: string;
  version: string;
  error?: string;
}

export async function checkWebAuth(): Promise<WebHealthStatus> {
  const token = getWebToken();
  const headers: Record<string, string> = {};
  if (token) {
    headers["Authorization"] = `Bearer ${token}`;
  }
  try {
    const resp = await fetch("/api/health", { headers });
    if (resp.status === 401) {
      return {
        ok: false,
        authRequired: true,
        fritzHost: "",
        version: "",
        error: token ? "API-Token wurde vom Server abgelehnt." : undefined,
      };
    }
    if (!resp.ok) {
      return {
        ok: false,
        authRequired: false,
        fritzHost: "",
        version: "",
        error: `Server meldet HTTP ${resp.status}`,
      };
    }
    const data = await resp.json();
    return {
      ok: true,
      authRequired: false,
      fritzHost: data.fritzHost || "fritz.box",
      version: data.version || "",
    };
  } catch (err) {
    return {
      ok: false,
      authRequired: false,
      fritzHost: "",
      version: "",
      error: `Server nicht erreichbar: ${String(err)}`,
    };
  }
}

async function webFetch<T>(
  path: string,
  options: { method?: "GET" | "POST"; body?: unknown } = {}
): Promise<T> {
  const token = getWebToken();
  const headers: Record<string, string> = {};
  if (token) {
    headers["Authorization"] = `Bearer ${token}`;
  }
  if (options.body !== undefined) {
    headers["Content-Type"] = "application/json";
  }

  const resp = await fetch(path, {
    method: options.method || "GET",
    headers,
    body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
  });

  if (resp.status === 401) {
    window.dispatchEvent(new CustomEvent("fritz-web-unauthorized"));
    throw new Error("Sitzung abgelaufen oder API-Token ungültig.");
  }

  const text = await resp.text();
  if (!resp.ok) {
    throw new Error(text.trim() || `Server meldet HTTP ${resp.status}`);
  }
  if (!text.trim()) {
    return undefined as T;
  }
  return JSON.parse(text) as T;
}

function sanitizeTelNumber(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.includes("@")) {
    return trimmed.replace(/[^a-zA-Z0-9+*#@._-]/g, "");
  }
  return trimmed.replace(/[^0-9+*#]/g, "");
}

export async function callBackend<T>(
  cmd: string,
  args?: Record<string, unknown>
): Promise<T> {
  if (isTauriRuntime()) {
    return tauriInvoke<T>(cmd, args);
  }

  const a = args || {};
  switch (cmd) {
    case "get_internet_status":
      return webFetch<T>("/api/internet/status");
    case "reconnect_internet":
      return webFetch<T>("/api/internet/reconnect", { method: "POST" });
    case "get_throughput_sample":
      return webFetch<T>("/api/throughput/latest");
    case "get_throughput_history":
      return webFetch<T>(
        `/api/history/throughput?range=${encodeURIComponent(String(a.range || "day"))}`
      );
    case "get_volume_history":
      return webFetch<T>(
        `/api/history/volume?range=${encodeURIComponent(String(a.range || "day"))}`
      );
    case "get_network_hosts":
      return webFetch<T>("/api/hosts");
    case "wake_on_lan":
      return webFetch<T>("/api/hosts/wol", {
        method: "POST",
        body: { macAddress: a.macAddress },
      });
    case "set_host_wan_access":
      return webFetch<T>("/api/hosts/wan-access", {
        method: "POST",
        body: { ipAddress: a.ipAddress, disallow: a.disallow },
      });
    case "get_device_presence":
      return webFetch<T>("/api/history/presence");
    case "get_system_status":
      return webFetch<T>("/api/system/status");
    case "get_device_log":
      return webFetch<T>("/api/system/log");
    case "get_smart_home_devices":
      return webFetch<T>("/api/smarthome/devices");
    case "set_smart_home_switch":
      return webFetch<T>("/api/smarthome/switch", {
        method: "POST",
        body: { ain: a.ain, turnOn: a.turnOn },
      });
    case "set_smart_home_target_temp":
      return webFetch<T>("/api/smarthome/target-temp", {
        method: "POST",
        body: { ain: a.ain, tempCelsius: a.tempCelsius },
      });
    case "get_smart_home_history":
      return webFetch<T>(
        `/api/history/smarthome?ain=${encodeURIComponent(String(a.ain || ""))}&range=${encodeURIComponent(String(a.range || "day"))}`
      );
    case "get_dsl_line_info":
      return webFetch<T>("/api/dsl/info");
    case "get_dsl_history":
      return webFetch<T>(
        `/api/history/dsl?range=${encodeURIComponent(String(a.range || "day"))}`
      );
    case "get_wlan_networks":
      return webFetch<T>("/api/wlan");
    case "set_wlan_enabled":
      return webFetch<T>("/api/wlan/enabled", {
        method: "POST",
        body: { serviceIndex: a.serviceIndex, enabled: a.enabled },
      });
    case "get_call_list":
      return webFetch<T>("/api/telephony/calls");
    case "get_phonebook_contacts":
      return webFetch<T>("/api/telephony/contacts");
    case "get_tam_overview":
      return webFetch<T>("/api/telephony/tam");
    case "get_tam_message_audio":
      return webFetch<T>(
        `/api/telephony/tam/audio?path=${encodeURIComponent(String(a.path || ""))}`
      );
    case "mark_tam_message":
      return webFetch<T>("/api/telephony/tam/mark", {
        method: "POST",
        body: {
          tamIndex: a.tamIndex,
          messageIndex: a.messageIndex,
          markedAsRead: a.markedAsRead,
        },
      });
    case "delete_tam_message":
      return webFetch<T>("/api/telephony/tam/delete", {
        method: "POST",
        body: {
          tamIndex: a.tamIndex,
          messageIndex: a.messageIndex,
        },
      });
    case "block_phone_number":
      return webFetch<T>("/api/telephony/block", {
        method: "POST",
        body: { number: a.number, label: a.label },
      });
    case "get_callmonitor_status":
      return webFetch<T>("/api/telephony/callmonitor/status");
    case "dial_number": {
      const target = sanitizeTelNumber(String(a.number || ""));
      if (!target) {
        throw new Error("Ungültige Rufnummer.");
      }
      const scheme = target.includes("@") ? "sip" : "tel";
      window.location.href = `${scheme}:${target}`;
      return `${scheme}:${target} an Telefon-/SIP-App übergeben.` as T;
    }
    default:
      throw new Error(`Befehl "${cmd}" ist im WebUI nicht verfügbar.`);
  }
}

// --- Shared SSE EventSource for WebUI live updates ---

let sharedEventSource: EventSource | null = null;
const sseListeners = new Map<string, Set<(payload: unknown) => void>>();

function ensureEventSource() {
  if (sharedEventSource || typeof EventSource === "undefined") {
    return;
  }
  const token = getWebToken();
  const url = token
    ? `/api/events?token=${encodeURIComponent(token)}`
    : "/api/events";
  const es = new EventSource(url);
  sharedEventSource = es;

  for (const eventName of ["throughput-sample", "callmonitor-status", "callmonitor-event"]) {
    es.addEventListener(eventName, (msg: Event) => {
      const dataStr = (msg as MessageEvent).data;
      if (!dataStr) return;
      try {
        const parsed = JSON.parse(dataStr);
        const handlers = sseListeners.get(eventName);
        if (handlers) {
          for (const fn of handlers) {
            fn(parsed);
          }
        }
      } catch {
        // Ignore malformed event payloads
      }
    });
  }
}

export function resetEventSource() {
  if (sharedEventSource) {
    sharedEventSource.close();
    sharedEventSource = null;
  }
  if (sseListeners.size > 0 && !isTauriRuntime()) {
    ensureEventSource();
  }
}

export async function listenBackend<T>(
  eventName: string,
  handler: (payload: T) => void
): Promise<UnlistenFn> {
  if (isTauriRuntime()) {
    return tauriListen<T>(eventName, (ev) => handler(ev.payload));
  }

  let set = sseListeners.get(eventName);
  if (!set) {
    set = new Set();
    sseListeners.set(eventName, set);
  }
  const wrapped = (payload: unknown) => handler(payload as T);
  set.add(wrapped);
  ensureEventSource();

  return () => {
    const current = sseListeners.get(eventName);
    if (current) {
      current.delete(wrapped);
      if (current.size === 0) {
        sseListeners.delete(eventName);
      }
    }
    if (sseListeners.size === 0 && sharedEventSource) {
      sharedEventSource.close();
      sharedEventSource = null;
    }
  };
}
