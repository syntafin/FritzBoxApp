const enNumber = new Intl.NumberFormat("en-GB", {
  maximumFractionDigits: 1,
  minimumFractionDigits: 1,
});

export function formatBitRate(bps: number | null | undefined): string {
  if (bps === null || bps === undefined) {
    return "Unavailable";
  }
  if (bps >= 1_000_000_000) {
    return `${enNumber.format(bps / 1_000_000_000)} Gbit/s`;
  }
  if (bps >= 1_000_000) {
    return `${enNumber.format(bps / 1_000_000)} Mbit/s`;
  }
  if (bps >= 1_000) {
    return `${Math.round(bps / 1_000)} kbit/s`;
  }
  return `${bps} bit/s`;
}

export function formatByteRateAsMbit(bytesPerSec: number): string {
  return formatBitRate(bytesPerSec * 8);
}

export function formatByteRate(bytesPerSec: number): string {
  if (bytesPerSec >= 1_000_000) {
    return `${enNumber.format(bytesPerSec / 1_000_000)} MB/s`;
  }
  if (bytesPerSec >= 1_000) {
    return `${enNumber.format(bytesPerSec / 1_000)} KB/s`;
  }
  return `${bytesPerSec} B/s`;
}

export function formatTotalBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined) {
    return "Unavailable";
  }
  if (bytes >= 1_000_000_000_000) {
    return `${enNumber.format(bytes / 1_000_000_000_000)} TB`;
  }
  if (bytes >= 1_000_000_000) {
    return `${enNumber.format(bytes / 1_000_000_000)} GB`;
  }
  if (bytes >= 1_000_000) {
    return `${enNumber.format(bytes / 1_000_000)} MB`;
  }
  return `${Math.round(bytes / 1_000)} KB`;
}

export function formatUptime(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined) {
    return "Unavailable";
  }
  const days = Math.floor(seconds / 86400);
  const hours = Math.floor((seconds % 86400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (days > 0) {
    return `${days} d, ${hours} hr, ${minutes} min`;
  }
  if (hours > 0) {
    return `${hours} hr, ${minutes} min`;
  }
  return `${minutes} min`;
}

export function formatInterfaceLabel(raw: string): string {
  const lower = raw.toLowerCase();
  if (lower.includes("802.11") || lower.includes("wlan")) {
    return "Wi-Fi";
  }
  if (lower.includes("ethernet")) {
    return "LAN";
  }
  if (lower.includes("homeplug") || lower.includes("plc")) {
    return "Powerline";
  }
  return raw || "Unknown";
}
