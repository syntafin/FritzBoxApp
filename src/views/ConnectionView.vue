<script setup lang="ts">
import { useConnectionStore } from "../stores/connection";
import { formatUptime } from "../utils/format";

const store = useConnectionStore();
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Connection & credentials</h1>
        <p>Manage the FRITZ!Box address, store the password in Windows Credential Manager, and test the APIs.</p>
      </div>
    </header>

    <section class="panel" aria-labelledby="settings-heading">
      <h2 id="settings-heading">FRITZ!Box credentials</h2>

      <p v-if="store.loadingSettings" class="empty-state" role="status">
        Loading saved connection settings...
      </p>

      <div v-if="store.saveMessage" class="notice ok" role="status">
        {{ store.saveMessage }}
      </div>

      <div v-if="store.errorMessage" class="notice error" role="alert">
        {{ store.errorMessage }}
      </div>

      <form class="form-grid" @submit.prevent="store.runConnectionTest">
        <div class="field">
          <label for="fritz-host">FRITZ!Box address</label>
          <input
            id="fritz-host"
            v-model="store.host"
            type="text"
            placeholder="fritz.box or 192.168.178.1"
            autocomplete="off"
            required
          />
        </div>

        <div class="field">
          <label for="fritz-user">Username</label>
          <input
            id="fritz-user"
            v-model="store.username"
            type="text"
            placeholder="FRITZ!Box username (required on current FRITZ!OS versions)"
            autocomplete="username"
          />
        </div>

        <div class="field">
          <label for="fritz-password">Password</label>
          <input
            id="fritz-password"
            v-model="store.password"
            type="password"
            :placeholder="
              store.hasStoredPassword
                ? 'Saved in Windows Credential Manager (leave blank to keep it)'
                : 'FRITZ!Box password'
            "
            autocomplete="current-password"
          />
          <span class="field-hint">
            The password is stored only in Windows Credential Manager.
          </span>
        </div>

        <label class="checkbox-row">
          <input v-model="store.useHttps" type="checkbox" />
          <span>Use HTTPS (port 443 for AHA, port 49443 for TR-064)</span>
        </label>

        <label v-if="store.useHttps" class="checkbox-row">
          <input v-model="store.acceptInvalidCerts" type="checkbox" />
          <span>Accept the self-signed FRITZ!Box certificate on the home network</span>
        </label>

        <label class="checkbox-row">
          <input v-model="store.minimizeToTray" type="checkbox" />
          <span>Minimize to the system tray on close (statistics continue in the background)</span>
        </label>

        <label class="checkbox-row">
          <input v-model="store.desktopNotifications" type="checkbox" />
          <span>Enable Windows desktop notifications (e.g. for incoming calls)</span>
        </label>

        <label class="checkbox-row">
          <input
            type="checkbox"
            :checked="store.autostartEnabled"
            :disabled="store.autostartBusy"
            @change="store.toggleAutostart(($event.target as HTMLInputElement).checked)"
          />
          <span>Start FritzBoxApp automatically with Windows</span>
        </label>

        <label class="checkbox-row">
          <input
            type="checkbox"
            :checked="store.startAsAdmin"
            :disabled="store.startAsAdminBusy"
            @change="store.toggleStartAsAdmin(($event.target as HTMLInputElement).checked)"
          />
          <span>
            Standardmäßig als Administrator starten (für volle ETW-Byte-Messung pro Anwendung;
            beim Windows-Autostart ohne UAC-Abfrage über die Aufgabenplanung)
          </span>
        </label>

        <div class="actions">
          <button
            type="submit"
            class="primary"
            :disabled="store.testing || store.loadingSettings"
          >
            {{ store.testing ? "Checking connection..." : "Test connection" }}
          </button>

          <button
            type="button"
            :disabled="store.saving || store.loadingSettings"
            @click="store.saveSettings"
          >
            {{ store.saving ? "Saving..." : "Save settings" }}
          </button>

          <button
            type="button"
            :disabled="store.loadingSettings"
            @click="store.sendTestNotification"
          >
            Test notification
          </button>

          <button
            v-if="store.hasStoredPassword"
            type="button"
            :disabled="store.saving || store.testing"
            @click="store.clearPassword"
          >
            Delete saved password
          </button>
        </div>
      </form>
    </section>

    <section class="panel" aria-labelledby="collector-heading">
      <h2 id="collector-heading">24/7 statistics server (Synology NAS / Docker, optional)</h2>
      <p class="field-hint" style="margin: 0 0 1rem">
        If you run the <code>fritz-server</code> container on your NAS, it collects throughput,
        data usage, device online time, smart home readings, and DSL data around the clock
        and displays it here. Leave blank to store data only on this PC.
      </p>

      <div
        v-if="store.collectorTestResult"
        class="notice"
        :class="store.collectorTestResult.ok ? 'ok' : 'error'"
        role="status"
      >
        {{ store.collectorTestResult.message }}
      </div>

      <div class="form-grid">
        <div class="field">
          <label for="collector-url">Server URL</label>
          <input
            id="collector-url"
            v-model="store.collectorUrl"
            type="text"
            placeholder="e.g. http://192.168.178.10:8787"
            autocomplete="off"
          />
        </div>

        <div class="field">
          <label for="collector-token">API token (optional)</label>
          <input
            id="collector-token"
            v-model="store.collectorToken"
            type="password"
            placeholder="Only required if API token is set in the container"
            autocomplete="off"
          />
        </div>

        <label class="checkbox-row">
          <input v-model="store.serverProxyLive" type="checkbox" />
          <span>
            Get smart home and live data from the server (avoids duplicate FRITZ!Box sessions and rate limits)
          </span>
        </label>

        <div class="actions">
          <button
            type="button"
            :disabled="store.collectorTesting || !store.collectorUrl.trim()"
            @click="store.testCollectorServer"
          >
            {{ store.collectorTesting ? "Checking server..." : "Test server" }}
          </button>
          <button
            type="button"
            :disabled="store.saving || store.loadingSettings"
            @click="store.saveSettings"
          >
            Save settings
          </button>
        </div>
      </div>
    </section>

    <section class="panel" aria-labelledby="dialer-heading">
      <h2 id="dialer-heading">External SIP client (e.g. MicroSIP)</h2>
      <p class="field-hint" style="margin: 0 0 1rem">
        Phone numbers from call history, phone book, and voicemail are sent to your
        installed SIP client with one click. The Windows URI handler is used by default
        (enable this in MicroSIP under <em>Settings → Handle tel:/sip: links</em>); optionally,
        you can configure an EXE as a fallback or launch target.
      </p>

      <div class="form-grid">
        <div class="field">
          <label for="dialer-mode">Handoff mode</label>
          <select id="dialer-mode" v-model="store.dialerMode">
            <option value="uri">System URI handler (with optional EXE fallback)</option>
            <option value="executable">Launch program directly (e.g. portable MicroSIP.exe)</option>
          </select>
        </div>

        <div v-if="store.dialerMode === 'uri'" class="field">
          <label for="dialer-scheme">URI protocol</label>
          <select id="dialer-scheme" v-model="store.dialerScheme">
            <option value="tel">tel: (default)</option>
            <option value="sip">sip:</option>
            <option value="callto">callto:</option>
          </select>
        </div>

        <div class="field">
          <label for="dialer-exe">
            {{
              store.dialerMode === "executable"
                ? "Program path (microsip.exe)"
                : "Fallback program path (optional, e.g. microsip.exe)"
            }}
          </label>
          <input
            id="dialer-exe"
            v-model="store.dialerExePath"
            type="text"
            placeholder="e.g. C:\Tools\MicroSIP\microsip.exe"
            autocomplete="off"
          />
        </div>

        <div class="actions">
          <button
            type="button"
            :disabled="store.saving || store.loadingSettings"
            @click="store.saveSettings"
          >
            {{ store.saving ? "Saving..." : "Save settings" }}
          </button>
        </div>
      </div>
    </section>

    <section class="panel" aria-labelledby="results-heading">
      <h2 id="results-heading">Connection test results</h2>

      <p v-if="store.testing" class="empty-state" role="status">
        Checking TR-064 (device info) and AHA (smart home login)...
      </p>

      <p v-else-if="!store.testReport" class="empty-state">
        No connection test has been run in this session.
      </p>

      <div v-else class="form-grid" style="max-width: none">
        <div class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.5rem">
            <strong>TR-064 (Internet, network, telephony, system)</strong>
            <span class="status-tag" :class="store.testReport.tr064.ok ? 'ok' : 'error'">
              {{ store.testReport.tr064.ok ? "Connected" : "Failed" }}
            </span>
          </div>

          <dl v-if="store.testReport.tr064.deviceInfo" class="meta-list">
            <dt>Model</dt>
            <dd>{{ store.testReport.tr064.deviceInfo.modelName }}</dd>
            <dt>FRITZ!OS</dt>
            <dd class="tabular">{{ store.testReport.tr064.deviceInfo.softwareVersion }}</dd>
            <dt>Uptime</dt>
            <dd class="tabular">{{ formatUptime(store.testReport.tr064.deviceInfo.uptimeSeconds) }}</dd>
          </dl>

          <p v-else class="notice error" role="alert" style="margin-bottom: 0">
            {{ store.testReport.tr064.error }}
          </p>
        </div>

        <div class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.5rem">
            <strong>AHA interface (Smart Home)</strong>
            <span class="status-tag" :class="store.testReport.aha.ok ? 'ok' : 'error'">
              {{ store.testReport.aha.ok ? "Connected" : "Failed" }}
            </span>
          </div>

          <dl v-if="store.testReport.aha.ok" class="meta-list">
            <dt>Authentication method</dt>
            <dd>{{ store.testReport.aha.authMode }}</dd>
            <dt>Detected smart home devices</dt>
            <dd class="tabular">{{ store.testReport.aha.deviceCount }}</dd>
          </dl>

          <p v-else class="notice error" role="alert" style="margin-bottom: 0">
            {{ store.testReport.aha.error }}
          </p>
        </div>
      </div>
    </section>
  </div>
</template>
