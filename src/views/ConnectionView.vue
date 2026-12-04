<script setup lang="ts">
import { useConnectionStore } from "../stores/connection";
import { formatUptime } from "../utils/format";

const store = useConnectionStore();
</script>

<template>
  <div>
    <header class="view-header">
      <div>
        <h1>Verbindung & Zugangsdaten</h1>
        <p>FRITZ!Box-Adresse verwalten, Passwort im Windows-Tresor sichern und APIs testen.</p>
      </div>
    </header>

    <section class="panel" aria-labelledby="settings-heading">
      <h2 id="settings-heading">FRITZ!Box-Zugangsdaten</h2>

      <p v-if="store.loadingSettings" class="empty-state" role="status">
        Gespeicherte Verbindungsdaten werden geladen...
      </p>

      <div v-if="store.saveMessage" class="notice ok" role="status">
        {{ store.saveMessage }}
      </div>

      <div v-if="store.errorMessage" class="notice error" role="alert">
        {{ store.errorMessage }}
      </div>

      <form class="form-grid" @submit.prevent="store.runConnectionTest">
        <div class="field">
          <label for="fritz-host">FRITZ!Box-Adresse</label>
          <input
            id="fritz-host"
            v-model="store.host"
            type="text"
            placeholder="fritz.box oder 192.168.178.1"
            autocomplete="off"
            required
          />
        </div>

        <div class="field">
          <label for="fritz-user">Benutzername</label>
          <input
            id="fritz-user"
            v-model="store.username"
            type="text"
            placeholder="FRITZ!Box-Benutzername (optional bei älteren Modellen)"
            autocomplete="username"
          />
        </div>

        <div class="field">
          <label for="fritz-password">Passwort</label>
          <input
            id="fritz-password"
            v-model="store.password"
            type="password"
            :placeholder="
              store.hasStoredPassword
                ? 'Im Windows-Tresor hinterlegt (leer lassen zum Beibehalten)'
                : 'FRITZ!Box-Passwort'
            "
            autocomplete="current-password"
          />
          <span class="field-hint">
            Das Passwort wird ausschließlich im Windows-Anmeldeinformations-Tresor gespeichert.
          </span>
        </div>

        <label class="checkbox-row">
          <input v-model="store.useHttps" type="checkbox" />
          <span>HTTPS verwenden (Port 443 für AHA, Port 49443 für TR-064)</span>
        </label>

        <label v-if="store.useHttps" class="checkbox-row">
          <input v-model="store.acceptInvalidCerts" type="checkbox" />
          <span>Selbstsigniertes FRITZ!Box-Zertifikat im Heimnetz akzeptieren</span>
        </label>

        <label class="checkbox-row">
          <input v-model="store.minimizeToTray" type="checkbox" />
          <span>Beim Schließen in den System-Tray minimieren (Statistik läuft im Hintergrund weiter)</span>
        </label>

        <label class="checkbox-row">
          <input v-model="store.desktopNotifications" type="checkbox" />
          <span>Windows-Desktop-Benachrichtigungen aktivieren (z. B. bei eingehenden Anrufen)</span>
        </label>

        <label class="checkbox-row">
          <input
            type="checkbox"
            :checked="store.autostartEnabled"
            :disabled="store.autostartBusy"
            @change="store.toggleAutostart(($event.target as HTMLInputElement).checked)"
          />
          <span>FritzBoxApp automatisch mit Windows starten</span>
        </label>

        <div class="actions">
          <button
            type="submit"
            class="primary"
            :disabled="store.testing || store.loadingSettings"
          >
            {{ store.testing ? "Verbindung wird geprüft..." : "Verbindung testen" }}
          </button>

          <button
            type="button"
            :disabled="store.saving || store.loadingSettings"
            @click="store.saveSettings"
          >
            {{ store.saving ? "Speichert..." : "Einstellungen speichern" }}
          </button>

          <button
            type="button"
            :disabled="store.loadingSettings"
            @click="store.sendTestNotification"
          >
            Test-Benachrichtigung
          </button>

          <button
            v-if="store.hasStoredPassword"
            type="button"
            :disabled="store.saving || store.testing"
            @click="store.clearPassword"
          >
            Gespeichertes Passwort löschen
          </button>
        </div>
      </form>
    </section>

    <section class="panel" aria-labelledby="collector-heading">
      <h2 id="collector-heading">24/7 Statistik-Server (Synology NAS / Docker, optional)</h2>
      <p class="field-hint" style="margin: 0 0 1rem">
        Wenn du den <code>fritz-server</code>-Container auf deinem NAS betreibst, werden Durchsatz,
        Datenvolumen, Geräte-Onlinezeiten, Smart-Home-Werte und DSL-Daten rund um die Uhr gesammelt
        und hier nahtlos angezeigt. Leer lassen für reine lokale Speicherung auf diesem PC.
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
          <label for="collector-url">Server-URL</label>
          <input
            id="collector-url"
            v-model="store.collectorUrl"
            type="text"
            placeholder="z. B. http://192.168.178.10:8787"
            autocomplete="off"
          />
        </div>

        <div class="field">
          <label for="collector-token">API-Token (optional)</label>
          <input
            id="collector-token"
            v-model="store.collectorToken"
            type="password"
            placeholder="Nur nötig, falls API_TOKEN im Container gesetzt ist"
            autocomplete="off"
          />
        </div>

        <label class="checkbox-row">
          <input v-model="store.serverProxyLive" type="checkbox" />
          <span>
            Smart Home & Live-Daten über Server beziehen (vermeidet doppelte FRITZ!Box-Sessions und Rate-Limits)
          </span>
        </label>

        <div class="actions">
          <button
            type="button"
            :disabled="store.collectorTesting || !store.collectorUrl.trim()"
            @click="store.testCollectorServer"
          >
            {{ store.collectorTesting ? "Prüft Server..." : "Server testen" }}
          </button>
          <button
            type="button"
            :disabled="store.saving || store.loadingSettings"
            @click="store.saveSettings"
          >
            Einstellungen speichern
          </button>
        </div>
      </div>
    </section>

    <section class="panel" aria-labelledby="dialer-heading">
      <h2 id="dialer-heading">Externer SIP-Client (z. B. MicroSIP)</h2>
      <p class="field-hint" style="margin: 0 0 1rem">
        Rufnummern aus Anrufliste, Telefonbuch und Anrufbeantworter werden per Klick an deinen
        installierten SIP-Client übergeben. Standardmäßig wird der Windows-URI-Handler genutzt
        (in MicroSIP unter <em>Einstellungen → Handle tel:/sip: links</em> aktivierbar); optional
        kann eine EXE als Fallback oder Direktstart hinterlegt werden.
      </p>

      <div class="form-grid">
        <div class="field">
          <label for="dialer-mode">Übergabe-Modus</label>
          <select id="dialer-mode" v-model="store.dialerMode">
            <option value="uri">System-URI-Handler (mit optionalem EXE-Fallback)</option>
            <option value="executable">Programm direkt starten (z. B. portable MicroSIP.exe)</option>
          </select>
        </div>

        <div v-if="store.dialerMode === 'uri'" class="field">
          <label for="dialer-scheme">URI-Protokoll</label>
          <select id="dialer-scheme" v-model="store.dialerScheme">
            <option value="tel">tel: (Standard)</option>
            <option value="sip">sip:</option>
            <option value="callto">callto:</option>
          </select>
        </div>

        <div class="field">
          <label for="dialer-exe">
            {{
              store.dialerMode === "executable"
                ? "Programmpfad (microsip.exe)"
                : "Fallback-Programmpfad (optional, z. B. microsip.exe)"
            }}
          </label>
          <input
            id="dialer-exe"
            v-model="store.dialerExePath"
            type="text"
            placeholder="z. B. C:\Tools\MicroSIP\microsip.exe"
            autocomplete="off"
          />
        </div>

        <div class="actions">
          <button
            type="button"
            :disabled="store.saving || store.loadingSettings"
            @click="store.saveSettings"
          >
            {{ store.saving ? "Speichert..." : "Einstellungen speichern" }}
          </button>
        </div>
      </div>
    </section>

    <section class="panel" aria-labelledby="results-heading">
      <h2 id="results-heading">Ergebnis des Verbindungstests</h2>

      <p v-if="store.testing" class="empty-state" role="status">
        TR-064 (Geräteinfo) und AHA (Smart-Home-Login) werden abgefragt...
      </p>

      <p v-else-if="!store.testReport" class="empty-state">
        Noch kein Verbindungstest in dieser Sitzung ausgeführt.
      </p>

      <div v-else class="form-grid" style="max-width: none">
        <div class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.5rem">
            <strong>TR-064 (Internet, Netzwerk, Telefonie, System)</strong>
            <span class="status-tag" :class="store.testReport.tr064.ok ? 'ok' : 'error'">
              {{ store.testReport.tr064.ok ? "Verbunden" : "Fehlgeschlagen" }}
            </span>
          </div>

          <dl v-if="store.testReport.tr064.deviceInfo" class="meta-list">
            <dt>Modell</dt>
            <dd>{{ store.testReport.tr064.deviceInfo.modelName }}</dd>
            <dt>FRITZ!OS</dt>
            <dd class="tabular">{{ store.testReport.tr064.deviceInfo.softwareVersion }}</dd>
            <dt>Laufzeit</dt>
            <dd class="tabular">{{ formatUptime(store.testReport.tr064.deviceInfo.uptimeSeconds) }}</dd>
          </dl>

          <p v-else class="notice error" role="alert" style="margin-bottom: 0">
            {{ store.testReport.tr064.error }}
          </p>
        </div>

        <div class="metric-box">
          <div class="panel-header" style="margin-bottom: 0.5rem">
            <strong>AHA-Schnittstelle (Smart Home)</strong>
            <span class="status-tag" :class="store.testReport.aha.ok ? 'ok' : 'error'">
              {{ store.testReport.aha.ok ? "Verbunden" : "Fehlgeschlagen" }}
            </span>
          </div>

          <dl v-if="store.testReport.aha.ok" class="meta-list">
            <dt>Anmeldeverfahren</dt>
            <dd>{{ store.testReport.aha.authMode }}</dd>
            <dt>Erkannte Smart-Home-Geräte</dt>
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
