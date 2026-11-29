use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{FritzError, Result};
use crate::tr064::Tr064Client;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InternetStatus {
    pub connected: bool,
    pub connection_status: String,
    pub connection_type: String,
    pub external_ip: Option<String>,
    pub uptime_seconds: Option<u64>,
    pub access_type: Option<String>,
    pub physical_link_status: Option<String>,
    pub max_downstream_bps: Option<u64>,
    pub max_upstream_bps: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThroughputSample {
    pub timestamp_ms: u64,
    pub downstream_bytes_per_sec: u64,
    pub upstream_bytes_per_sec: u64,
    pub total_bytes_received: Option<u64>,
    pub total_bytes_sent: Option<u64>,
}

impl Tr064Client {
    /// Fetches WAN connection status, external IP, uptime, and physical link rates.
    /// Tries `WANPPPConnection:1` first (typical for DSL), then falls back to `WANIPConnection:1`
    /// (typical for Cable, Fiber, or IP-Client setups).
    pub async fn get_internet_status(&self) -> Result<InternetStatus> {
        let (conn_type, status_xml, ip_xml) = match self
            .soap_call(
                "/upnp/control/wanpppconn1",
                "urn:dslforum-org:service:WANPPPConnection:1",
                "GetStatusInfo",
                "",
            )
            .await
        {
            Ok(xml) => {
                let ip = self
                    .soap_call(
                        "/upnp/control/wanpppconn1",
                        "urn:dslforum-org:service:WANPPPConnection:1",
                        "GetExternalIPAddress",
                        "",
                    )
                    .await
                    .ok();
                ("PPP".to_string(), xml, ip)
            }
            Err(_) => {
                let xml = self
                    .soap_call(
                        "/upnp/control/wanipconnection1",
                        "urn:dslforum-org:service:WANIPConnection:1",
                        "GetStatusInfo",
                        "",
                    )
                    .await?;
                let ip = self
                    .soap_call(
                        "/upnp/control/wanipconnection1",
                        "urn:dslforum-org:service:WANIPConnection:1",
                        "GetExternalIPAddress",
                        "",
                    )
                    .await
                    .ok();
                ("IP".to_string(), xml, ip)
            }
        };

        let link_xml = self
            .soap_call(
                "/upnp/control/wancommonifconfig1",
                "urn:dslforum-org:service:WANCommonInterfaceConfig:1",
                "GetCommonLinkProperties",
                "",
            )
            .await
            .ok();

        parse_internet_status(&conn_type, &status_xml, ip_xml.as_deref(), link_xml.as_deref())
    }

    /// Fetches live downstream/upstream byte rates.
    /// Primary: IGD `WANCommonInterfaceConfig:1#GetAddonInfos` (`/igdupnp/control/WANCommonIFC1`).
    /// Fallback: TR-064 `WANCommonInterfaceConfig:1#X_AVM-DE_GetOnlineMonitor`.
    pub async fn get_throughput_sample(&self) -> Result<ThroughputSample> {
        if let Ok(xml) = self
            .soap_call(
                "/igdupnp/control/WANCommonIFC1",
                "urn:schemas-upnp-org:service:WANCommonInterfaceConfig:1",
                "GetAddonInfos",
                "",
            )
            .await
        {
            if let Ok(sample) = parse_addon_infos(&xml) {
                return Ok(sample);
            }
        }

        let monitor_xml = self
            .soap_call(
                "/upnp/control/wancommonifconfig1",
                "urn:dslforum-org:service:WANCommonInterfaceConfig:1",
                "X_AVM-DE_GetOnlineMonitor",
                "<NewSyncGroupIndex>0</NewSyncGroupIndex>",
            )
            .await?;

        let rx_total = self
            .soap_call(
                "/upnp/control/wancommonifconfig1",
                "urn:dslforum-org:service:WANCommonInterfaceConfig:1",
                "GetTotalBytesReceived",
                "",
            )
            .await
            .ok()
            .and_then(|xml| find_tag_text(&xml, "NewTotalBytesReceived"))
            .and_then(|v| v.parse::<u64>().ok());

        let tx_total = self
            .soap_call(
                "/upnp/control/wancommonifconfig1",
                "urn:dslforum-org:service:WANCommonInterfaceConfig:1",
                "GetTotalBytesSent",
                "",
            )
            .await
            .ok()
            .and_then(|xml| find_tag_text(&xml, "NewTotalBytesSent"))
            .and_then(|v| v.parse::<u64>().ok());

        parse_online_monitor(&monitor_xml, rx_total, tx_total)
    }
}

fn find_tag_text(xml: &str, tag: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn parse_internet_status(
    conn_type: &str,
    status_xml: &str,
    ip_xml: Option<&str>,
    link_xml: Option<&str>,
) -> Result<InternetStatus> {
    let status_doc = roxmltree::Document::parse(status_xml)
        .map_err(|e| FritzError::Xml(format!("WAN-Status-XML ungültig: {e}")))?;

    let status_tag = |tag: &str| -> Option<String> {
        status_doc
            .descendants()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    };

    let connection_status = status_tag("NewConnectionStatus").unwrap_or_else(|| "Unknown".into());
    let connected = connection_status.eq_ignore_ascii_case("Connected");
    let uptime_seconds = status_tag("NewUptime").and_then(|v| v.parse::<u64>().ok());

    let external_ip = ip_xml
        .and_then(|xml| find_tag_text(xml, "NewExternalIPAddress"))
        .filter(|ip| ip != "0.0.0.0");

    let access_type = link_xml.and_then(|xml| find_tag_text(xml, "NewWANAccessType"));
    let physical_link_status =
        link_xml.and_then(|xml| find_tag_text(xml, "NewPhysicalLinkStatus"));
    let max_downstream_bps = link_xml
        .and_then(|xml| find_tag_text(xml, "NewLayer1DownstreamMaxBitRate"))
        .and_then(|v| v.parse::<u64>().ok());
    let max_upstream_bps = link_xml
        .and_then(|xml| find_tag_text(xml, "NewLayer1UpstreamMaxBitRate"))
        .and_then(|v| v.parse::<u64>().ok());

    Ok(InternetStatus {
        connected,
        connection_status,
        connection_type: conn_type.to_string(),
        external_ip,
        uptime_seconds,
        access_type,
        physical_link_status,
        max_downstream_bps,
        max_upstream_bps,
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_addon_infos(xml: &str) -> Result<ThroughputSample> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("GetAddonInfos-XML ungültig: {e}")))?;

    let get_u64 = |tag: &str| -> Option<u64> {
        doc.descendants()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
            .and_then(|t| t.trim().parse::<u64>().ok())
    };

    let downstream_bytes_per_sec = get_u64("NewByteReceiveRate").unwrap_or(0);
    let upstream_bytes_per_sec = get_u64("NewByteSendRate").unwrap_or(0);
    let total_bytes_received = get_u64("NewX_AVM_DE_TotalBytesReceived64")
        .or_else(|| get_u64("NewTotalBytesReceived"));
    let total_bytes_sent =
        get_u64("NewX_AVM_DE_TotalBytesSent64").or_else(|| get_u64("NewTotalBytesSent"));

    Ok(ThroughputSample {
        timestamp_ms: now_ms(),
        downstream_bytes_per_sec,
        upstream_bytes_per_sec,
        total_bytes_received,
        total_bytes_sent,
    })
}

fn parse_online_monitor(
    xml: &str,
    total_bytes_received: Option<u64>,
    total_bytes_sent: Option<u64>,
) -> Result<ThroughputSample> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("OnlineMonitor-XML ungültig: {e}")))?;

    let first_csv_u64 = |tag: &str| -> u64 {
        doc.descendants()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
            .and_then(|t| t.split(',').next())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };

    let downstream_bytes_per_sec = first_csv_u64("Newds_current_bps");
    let upstream_bytes_per_sec = first_csv_u64("Newus_current_bps");

    Ok(ThroughputSample {
        timestamp_ms: now_ms(),
        downstream_bytes_per_sec,
        upstream_bytes_per_sec,
        total_bytes_received,
        total_bytes_sent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_internet_status_and_throughput() {
        let status_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><u:GetStatusInfoResponse xmlns:u="urn:dslforum-org:service:WANPPPConnection:1">
                <NewConnectionStatus>Connected</NewConnectionStatus>
                <NewUptime>43210</NewUptime>
            </u:GetStatusInfoResponse></s:Body></s:Envelope>"#;
        let ip_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><u:GetExternalIPAddressResponse xmlns:u="urn:dslforum-org:service:WANPPPConnection:1">
                <NewExternalIPAddress>203.0.113.42</NewExternalIPAddress>
            </u:GetExternalIPAddressResponse></s:Body></s:Envelope>"#;
        let link_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><u:GetCommonLinkPropertiesResponse xmlns:u="urn:dslforum-org:service:WANCommonInterfaceConfig:1">
                <NewWANAccessType>DSL</NewWANAccessType>
                <NewLayer1UpstreamMaxBitRate>40000000</NewLayer1UpstreamMaxBitRate>
                <NewLayer1DownstreamMaxBitRate>100000000</NewLayer1DownstreamMaxBitRate>
                <NewPhysicalLinkStatus>Up</NewPhysicalLinkStatus>
            </u:GetCommonLinkPropertiesResponse></s:Body></s:Envelope>"#;

        let status = parse_internet_status("PPP", status_xml, Some(ip_xml), Some(link_xml))
            .expect("parses status");
        assert!(status.connected);
        assert_eq!(status.external_ip.as_deref(), Some("203.0.113.42"));
        assert_eq!(status.max_downstream_bps, Some(100_000_000));
        assert_eq!(status.max_upstream_bps, Some(40_000_000));

        let addon_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><u:GetAddonInfosResponse xmlns:u="urn:schemas-upnp-org:service:WANCommonInterfaceConfig:1">
                <NewByteReceiveRate>1250000</NewByteReceiveRate>
                <NewByteSendRate>250000</NewByteSendRate>
                <NewX_AVM_DE_TotalBytesReceived64>9999999999</NewX_AVM_DE_TotalBytesReceived64>
                <NewX_AVM_DE_TotalBytesSent64>1234567890</NewX_AVM_DE_TotalBytesSent64>
            </u:GetAddonInfosResponse></s:Body></s:Envelope>"#;

        let sample = parse_addon_infos(addon_xml).expect("parses throughput");
        assert_eq!(sample.downstream_bytes_per_sec, 1_250_000);
        assert_eq!(sample.upstream_bytes_per_sec, 250_000);
        assert_eq!(sample.total_bytes_received, Some(9_999_999_999));

        let monitor_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><u:X_AVM-DE_GetOnlineMonitorResponse xmlns:u="urn:dslforum-org:service:WANCommonInterfaceConfig:1">
                <Newds_current_bps>512000,400000,300000</Newds_current_bps>
                <Newus_current_bps>64000,50000,40000</Newus_current_bps>
            </u:X_AVM-DE_GetOnlineMonitorResponse></s:Body></s:Envelope>"#;

        let mon = parse_online_monitor(monitor_xml, Some(100), Some(50)).expect("parses monitor");
        assert_eq!(mon.downstream_bytes_per_sec, 512_000);
        assert_eq!(mon.upstream_bytes_per_sec, 64_000);
    }
}
