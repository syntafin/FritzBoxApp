use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{FritzError, Result};
use crate::tr064::Tr064Client;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkHost {
    pub name: String,
    pub ip_address: String,
    pub mac_address: String,
    pub active: bool,
    pub interface_type: String,
    pub speed_mbps: Option<u32>,
    pub is_guest: bool,
    pub disallowed: bool,
    pub mesh_parent: Option<String>,
    pub wifi_band: Option<String>,
    pub rx_speed_mbps: Option<u32>,
    pub tx_speed_mbps: Option<u32>,
}

#[derive(Debug, Clone, Default)]
struct MeshClientInfo {
    parent_name: Option<String>,
    wifi_band: Option<String>,
    rx_speed_mbps: Option<u32>,
    tx_speed_mbps: Option<u32>,
}

impl Tr064Client {
    /// Fetches all known home-network devices in one request via `Hosts:1#X_AVM-DE_GetHostListPath`
    /// and enriches active devices with Mesh topology & WLAN band/rate info if available.
    pub async fn get_network_hosts(&self) -> Result<Vec<NetworkHost>> {
        let path_xml = self
            .soap_call(
                "/upnp/control/hosts",
                "urn:dslforum-org:service:Hosts:1",
                "X_AVM-DE_GetHostListPath",
                "",
            )
            .await?;

        let list_path = parse_host_list_path(&path_xml)?;
        let list_xml = self.get_tr064_path(&list_path).await?;
        let mut hosts = parse_host_list_xml(&list_xml)?;

        if let Ok(mesh_map) = self.fetch_mesh_client_map().await {
            for host in &mut hosts {
                let mac_key = host.mac_address.to_uppercase();
                if let Some(info) = mesh_map.get(&mac_key) {
                    host.mesh_parent = info.parent_name.clone();
                    host.wifi_band = info.wifi_band.clone();
                    host.rx_speed_mbps = info.rx_speed_mbps;
                    host.tx_speed_mbps = info.tx_speed_mbps;
                }
            }
        }

        hosts.sort_by(|a, b| {
            b.active
                .cmp(&a.active)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        Ok(hosts)
    }

    async fn fetch_mesh_client_map(&self) -> Result<HashMap<String, MeshClientInfo>> {
        let path_xml = self
            .soap_call(
                "/upnp/control/hosts",
                "urn:dslforum-org:service:Hosts:1",
                "X_AVM-DE_GetMeshListPath",
                "",
            )
            .await?;

        let mesh_path = parse_mesh_list_path(&path_xml)?;
        let mesh_json = self.get_tr064_path(&mesh_path).await?;
        parse_mesh_topology_json(&mesh_json)
    }

    /// Blocks (`disallow = true`) or unblocks (`disallow = false`) WAN internet access for a device IP.
    pub async fn set_host_wan_access(&self, ip_address: &str, disallow: bool) -> Result<()> {
        let ip = ip_address.trim();
        if ip.is_empty() {
            return Err(FritzError::InvalidConfig(
                "IP address cannot be empty.".into(),
            ));
        }

        let flag = if disallow { 1 } else { 0 };
        let args =
            format!("<NewIPv4Address>{ip}</NewIPv4Address><NewDisallow>{flag}</NewDisallow>");
        self.soap_call(
            "/upnp/control/x_hostfilter",
            "urn:dslforum-org:service:X_AVM-DE_HostFilter:1",
            "DisallowWANAccessByIP",
            &args,
        )
        .await?;

        Ok(())
    }

    /// Sends a Wake-on-LAN magic packet from the FRITZ!Box to the given MAC address.
    pub async fn wake_on_lan(&self, mac_address: &str) -> Result<()> {
        let mac = mac_address.trim();
        if mac.is_empty() {
            return Err(FritzError::InvalidConfig(
                "MAC address cannot be empty.".into(),
            ));
        }

        let args = format!("<NewMACAddress>{mac}</NewMACAddress>");
        self.soap_call(
            "/upnp/control/hosts",
            "urn:dslforum-org:service:Hosts:1",
            "X_AVM-DE_WakeOnLANByMACAddress",
            &args,
        )
        .await?;

        Ok(())
    }
}

fn parse_host_list_path(xml: &str) -> Result<String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid HostListPath XML: {e}")))?;

    doc.descendants()
        .find(|n| n.has_tag_name("NewX_AVM-DE_HostListPath"))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            FritzError::Xml("NewX_AVM-DE_HostListPath is missing from the response.".into())
        })
}

fn parse_host_list_xml(xml: &str) -> Result<Vec<NetworkHost>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid host list XML: {e}")))?;

    let mut hosts = Vec::new();
    for item in doc.descendants().filter(|n| n.has_tag_name("Item")) {
        let child_text = |tag: &str| -> String {
            item.children()
                .find(|c| c.has_tag_name(tag))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim()
                .to_string()
        };

        let name = child_text("HostName");
        let ip_address = child_text("IPAddress");
        let mac_address = child_text("MACAddress");
        let active = child_text("Active") == "1";
        let interface_type = child_text("InterfaceType");
        let speed_mbps = child_text("X_AVM-DE_Speed")
            .parse::<u32>()
            .ok()
            .filter(|&v| v > 0);
        let is_guest = child_text("X_AVM-DE_Guest") == "1";
        let disallowed = child_text("X_AVM-DE_Disallow") == "1";

        hosts.push(NetworkHost {
            name: if name.is_empty() {
                ip_address.clone()
            } else {
                name
            },
            ip_address,
            mac_address,
            active,
            interface_type: if interface_type.is_empty() {
                "Unknown".into()
            } else {
                interface_type
            },
            speed_mbps,
            is_guest,
            disallowed,
            mesh_parent: None,
            wifi_band: None,
            rx_speed_mbps: None,
            tx_speed_mbps: None,
        });
    }

    Ok(hosts)
}

fn parse_mesh_list_path(xml: &str) -> Result<String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid MeshListPath XML: {e}")))?;

    doc.descendants()
        .find(|n| n.has_tag_name("NewX_AVM-DE_MeshListPath"))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            FritzError::Xml("NewX_AVM-DE_MeshListPath is missing from the response.".into())
        })
}

fn infer_wifi_band(iface_name: &str, opmode: &str) -> Option<String> {
    let combined = format!("{iface_name} {opmode}").to_lowercase();
    if combined.contains("6ghz") || combined.contains("6 ghz") || combined.contains("6g") {
        Some("6 GHz".into())
    } else if combined.contains("5ghz") || combined.contains("5 ghz") || combined.contains("5g") {
        Some("5 GHz".into())
    } else if combined.contains("2.4")
        || combined.contains("2,4")
        || combined.contains("24ghz")
        || combined.contains("2g")
    {
        Some("2,4 GHz".into())
    } else {
        None
    }
}

fn parse_mesh_topology_json(json_str: &str) -> Result<HashMap<String, MeshClientInfo>> {
    let root: Value = serde_json::from_str(json_str)
        .map_err(|e| FritzError::Xml(format!("Invalid mesh JSON: {e}")))?;

    let Some(nodes) = root.get("nodes").and_then(|v| v.as_array()) else {
        return Ok(HashMap::new());
    };

    let mut node_names: HashMap<String, String> = HashMap::new();
    let mut iface_meta: HashMap<String, (String, String, String)> = HashMap::new();

    for node in nodes {
        let uid = node.get("uid").and_then(|v| v.as_str()).unwrap_or("");
        let name = node
            .get("device_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !uid.is_empty() && !name.is_empty() {
            node_names.insert(uid.to_string(), name.to_string());
        }
        if let Some(ifaces) = node.get("node_interfaces").and_then(|v| v.as_array()) {
            for iface in ifaces {
                let i_uid = iface.get("uid").and_then(|v| v.as_str()).unwrap_or("");
                let i_name = iface.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let opmode = iface.get("opmode").and_then(|v| v.as_str()).unwrap_or("");
                if !i_uid.is_empty() {
                    iface_meta.insert(
                        i_uid.to_string(),
                        (uid.to_string(), i_name.to_string(), opmode.to_string()),
                    );
                }
            }
        }
    }

    let mut result: HashMap<String, MeshClientInfo> = HashMap::new();

    for node in nodes {
        let my_uid = node.get("uid").and_then(|v| v.as_str()).unwrap_or("");
        let role = node.get("mesh_role").and_then(|v| v.as_str()).unwrap_or("");
        if role.eq_ignore_ascii_case("master") {
            continue;
        }

        let Some(ifaces) = node.get("node_interfaces").and_then(|v| v.as_array()) else {
            continue;
        };

        let mut node_macs: Vec<String> = Vec::new();
        if let Some(m) = node.get("device_mac_address").and_then(|v| v.as_str()) {
            if !m.is_empty() {
                node_macs.push(m.to_uppercase());
            }
        }

        let mut info = MeshClientInfo::default();

        for iface in ifaces {
            if let Some(m) = iface.get("mac_address").and_then(|v| v.as_str()) {
                if !m.is_empty() {
                    let up = m.to_uppercase();
                    if !node_macs.contains(&up) {
                        node_macs.push(up);
                    }
                }
            }

            let Some(links) = iface.get("node_links").and_then(|v| v.as_array()) else {
                continue;
            };

            for link in links {
                let state = link.get("state").and_then(|v| v.as_str()).unwrap_or("");
                if !state.eq_ignore_ascii_case("CONNECTED") {
                    continue;
                }

                let n1 = link
                    .get("node_1_uid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let n2 = link
                    .get("node_2_uid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let if1 = link
                    .get("node_interface_1_uid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let if2 = link
                    .get("node_interface_2_uid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                let (peer_node_uid, peer_iface_uid) =
                    if n1 == my_uid { (n2, if2) } else { (n1, if1) };

                if let Some(parent) = node_names.get(peer_node_uid) {
                    info.parent_name = Some(parent.clone());
                }

                if let Some((_, p_name, p_opmode)) = iface_meta.get(peer_iface_uid) {
                    if let Some(band) = infer_wifi_band(p_name, p_opmode) {
                        info.wifi_band = Some(band);
                    }
                }

                let rx_kbps = link
                    .get("cur_data_rate_rx")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let tx_kbps = link
                    .get("cur_data_rate_tx")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if rx_kbps > 0 {
                    info.rx_speed_mbps = Some((rx_kbps / 1000).max(1) as u32);
                }
                if tx_kbps > 0 {
                    info.tx_speed_mbps = Some((tx_kbps / 1000).max(1) as u32);
                }
            }
        }

        if info.parent_name.is_some() || info.wifi_band.is_some() || info.rx_speed_mbps.is_some() {
            for mac in node_macs {
                result.insert(mac, info.clone());
            }
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_host_list_xml() {
        let sample = r#"<?xml version="1.0" encoding="utf-8"?>
        <List>
          <Item>
            <Index>1</Index>
            <IPAddress>192.168.178.20</IPAddress>
            <MACAddress>AA:BB:CC:DD:EE:FF</MACAddress>
            <Active>1</Active>
            <HostName>Workstation</HostName>
            <InterfaceType>Ethernet</InterfaceType>
            <X_AVM-DE_Speed>1000</X_AVM-DE_Speed>
            <X_AVM-DE_Guest>0</X_AVM-DE_Guest>
          </Item>
          <Item>
            <Index>2</Index>
            <IPAddress>192.168.178.42</IPAddress>
            <MACAddress>11:22:33:44:55:66</MACAddress>
            <Active>0</Active>
            <HostName>Handy</HostName>
            <InterfaceType>802.11</InterfaceType>
            <X_AVM-DE_Speed>0</X_AVM-DE_Speed>
            <X_AVM-DE_Guest>1</X_AVM-DE_Guest>
          </Item>
        </List>"#;

        let hosts = parse_host_list_xml(sample).expect("parses hosts");
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].name, "Workstation");
        assert!(hosts[0].active);
        assert_eq!(hosts[0].speed_mbps, Some(1000));
        assert!(!hosts[1].active);
        assert!(hosts[1].is_guest);

        let mesh_json = r#"{
          "nodes": [
            {
              "uid": "n-master",
              "device_name": "FRITZ!Box 7590",
              "mesh_role": "master",
              "node_interfaces": [
                { "uid": "if-5g", "name": "WLAN:5GHz", "opmode": "AP", "mac_address": "00:11:22:33:44:55", "node_links": [] }
              ]
            },
            {
              "uid": "n-client",
              "device_name": "Workstation",
              "device_mac_address": "AA:BB:CC:DD:EE:FF",
              "mesh_role": "none",
              "node_interfaces": [
                {
                  "uid": "if-c1",
                  "mac_address": "AA:BB:CC:DD:EE:FF",
                  "node_links": [
                    {
                      "state": "CONNECTED",
                      "node_1_uid": "n-master",
                      "node_2_uid": "n-client",
                      "node_interface_1_uid": "if-5g",
                      "node_interface_2_uid": "if-c1",
                      "cur_data_rate_rx": 866000,
                      "cur_data_rate_tx": 780000
                    }
                  ]
                }
              ]
            }
          ]
        }"#;

        let mesh_map = parse_mesh_topology_json(mesh_json).expect("parses mesh json");
        let info = mesh_map.get("AA:BB:CC:DD:EE:FF").expect("finds client");
        assert_eq!(info.parent_name.as_deref(), Some("FRITZ!Box 7590"));
        assert_eq!(info.wifi_band.as_deref(), Some("5 GHz"));
        assert_eq!(info.rx_speed_mbps, Some(866));
        assert_eq!(info.tx_speed_mbps, Some(780));
    }
}
