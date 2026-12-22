use serde::{Deserialize, Serialize};

use crate::error::{FritzError, Result};
use crate::tr064::Tr064Client;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallEntry {
    pub id: String,
    /// `incoming`, `missed`, `outgoing`, `active_incoming`, `rejected`, `active_outgoing`, `unknown`
    pub call_type: String,
    pub caller: String,
    pub called: String,
    pub name: String,
    pub device: String,
    pub date: String,
    pub duration: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNumber {
    pub number: String,
    pub number_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhonebookContact {
    pub phonebook_name: String,
    pub name: String,
    pub numbers: Vec<PhoneNumber>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TamInfo {
    pub index: u32,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TamMessage {
    pub tam_index: u32,
    pub message_index: u32,
    pub caller: String,
    pub called: String,
    pub name: String,
    pub date: String,
    pub duration: String,
    pub is_new: bool,
    pub path: String,
}

impl Tr064Client {
    /// Fetches recent calls via `X_AVM-DE_OnTel:1#GetCallList`.
    pub async fn get_call_list(&self) -> Result<Vec<CallEntry>> {
        let url_xml = self
            .soap_call(
                "/upnp/control/x_contact",
                "urn:dslforum-org:service:X_AVM-DE_OnTel:1",
                "GetCallList",
                "",
            )
            .await?;

        let list_url = extract_tag(&url_xml, "NewCallListURL").ok_or_else(|| {
            FritzError::Xml("NewCallListURL is missing from the response.".into())
        })?;
        let xml = self.get_tr064_path(&list_url).await?;
        parse_call_list_xml(&xml)
    }

    /// Fetches all contacts across available FRITZ!Box phonebooks.
    pub async fn get_phonebook_contacts(&self) -> Result<Vec<PhonebookContact>> {
        let ids_xml = self
            .soap_call(
                "/upnp/control/x_contact",
                "urn:dslforum-org:service:X_AVM-DE_OnTel:1",
                "GetPhonebookList",
                "",
            )
            .await?;

        let ids_raw = extract_tag(&ids_xml, "NewPhonebookList").unwrap_or_else(|| "0".into());
        let ids: Vec<u32> = ids_raw
            .split(',')
            .filter_map(|s| s.trim().parse::<u32>().ok())
            .collect();
        let ids = if ids.is_empty() { vec![0] } else { ids };

        let mut all_contacts = Vec::new();
        for id in ids {
            let args = format!("<NewPhonebookID>{id}</NewPhonebookID>");
            let Ok(pb_xml) = self
                .soap_call(
                    "/upnp/control/x_contact",
                    "urn:dslforum-org:service:X_AVM-DE_OnTel:1",
                    "GetPhonebook",
                    &args,
                )
                .await
            else {
                continue;
            };

            let pb_name = extract_tag(&pb_xml, "NewPhonebookName")
                .unwrap_or_else(|| format!("Phonebook {id}"));
            let Some(pb_url) = extract_tag(&pb_xml, "NewPhonebookURL") else {
                continue;
            };

            if let Ok(contacts_xml) = self.get_tr064_path(&pb_url).await {
                if let Ok(mut contacts) = parse_phonebook_xml(&contacts_xml, &pb_name) {
                    all_contacts.append(&mut contacts);
                }
            }
        }

        all_contacts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(all_contacts)
    }

    /// Fetches all answering machine (TAM) messages across configured TAM instances.
    pub async fn get_tam_messages(&self) -> Result<(Vec<TamInfo>, Vec<TamMessage>)> {
        let list_xml = self
            .soap_call(
                "/upnp/control/x_tam",
                "urn:dslforum-org:service:X_AVM-DE_TAM:1",
                "GetList",
                "",
            )
            .await?;

        let inner_xml = extract_tag(&list_xml, "NewTAMList").unwrap_or_default();
        let tams = parse_tam_list_xml(&inner_xml);

        let mut all_messages = Vec::new();
        for tam in &tams {
            let args = format!("<NewIndex>{}</NewIndex>", tam.index);
            let Ok(msg_url_xml) = self
                .soap_call(
                    "/upnp/control/x_tam",
                    "urn:dslforum-org:service:X_AVM-DE_TAM:1",
                    "GetMessageList",
                    &args,
                )
                .await
            else {
                continue;
            };

            let Some(url) = extract_tag(&msg_url_xml, "NewURL") else {
                continue;
            };

            if let Ok(msgs_xml) = self.get_tr064_path(&url).await {
                if let Ok(mut msgs) = parse_tam_messages_xml(&msgs_xml, tam.index) {
                    all_messages.append(&mut msgs);
                }
            }
        }

        Ok((tams, all_messages))
    }

    /// Marks an answering machine message as read (`marked_as_read = true`) or unread.
    pub async fn mark_tam_message(
        &self,
        tam_index: u32,
        message_index: u32,
        marked_as_read: bool,
    ) -> Result<()> {
        let flag = if marked_as_read { 1 } else { 0 };
        let args = format!(
            "<NewIndex>{tam_index}</NewIndex><NewMessageIndex>{message_index}</NewMessageIndex><NewMarkedAsRead>{flag}</NewMarkedAsRead>"
        );
        self.soap_call(
            "/upnp/control/x_tam",
            "urn:dslforum-org:service:X_AVM-DE_TAM:1",
            "MarkMessage",
            &args,
        )
        .await?;
        Ok(())
    }

    /// Permanently deletes an answering machine message on the FRITZ!Box.
    pub async fn delete_tam_message(&self, tam_index: u32, message_index: u32) -> Result<()> {
        let args = format!(
            "<NewIndex>{tam_index}</NewIndex><NewMessageIndex>{message_index}</NewMessageIndex>"
        );
        self.soap_call(
            "/upnp/control/x_tam",
            "urn:dslforum-org:service:X_AVM-DE_TAM:1",
            "DeleteMessage",
            &args,
        )
        .await?;
        Ok(())
    }

    /// Adds a phone number to the FRITZ!Box incoming call barring list (`SetCallBarringEntry`).
    pub async fn block_phone_number(&self, number: &str, label: &str) -> Result<()> {
        let num = number.trim();
        if num.is_empty() {
            return Err(FritzError::InvalidConfig(
                "Phone number cannot be empty.".into(),
            ));
        }
        let name = if label.trim().is_empty() {
            format!("Blocked ({num})")
        } else {
            label.trim().to_string()
        };

        let contact_xml = format!(
            "<contact><category>0</category><person><realName>{}</realName></person><telephony><number type=\"home\">{}</number></telephony></contact>",
            xml_escape(&name),
            xml_escape(num)
        );
        let args = format!(
            "<NewPhonebookEntryData>{}</NewPhonebookEntryData>",
            xml_escape(&contact_xml)
        );

        self.soap_call(
            "/upnp/control/x_contact",
            "urn:dslforum-org:service:X_AVM-DE_OnTel:1",
            "SetCallBarringEntry",
            &args,
        )
        .await?;
        Ok(())
    }
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn map_call_type(code: &str) -> String {
    match code {
        "1" => "incoming",
        "2" => "missed",
        "3" => "outgoing",
        "9" => "active_incoming",
        "10" => "rejected",
        "11" => "active_outgoing",
        _ => "unknown",
    }
    .to_string()
}

fn parse_call_list_xml(xml: &str) -> Result<Vec<CallEntry>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid call list XML: {e}")))?;

    let mut calls = Vec::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("Call")) {
        let child = |tag: &str| -> String {
            node.children()
                .find(|c| c.has_tag_name(tag))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim()
                .to_string()
        };

        let id = child("Id");
        let call_type = map_call_type(&child("Type"));
        let caller = child("Caller");
        let called = child("Called");
        let name = child("Name");
        let device = child("Device");
        let date = child("Date");
        let duration = child("Duration");

        calls.push(CallEntry {
            id,
            call_type,
            caller,
            called,
            name,
            device,
            date,
            duration,
        });
    }

    Ok(calls)
}

fn parse_phonebook_xml(xml: &str, phonebook_name: &str) -> Result<Vec<PhonebookContact>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid phonebook XML: {e}")))?;

    let mut contacts = Vec::new();
    for contact in doc.descendants().filter(|n| n.has_tag_name("contact")) {
        let name = contact
            .descendants()
            .find(|n| n.has_tag_name("realName"))
            .and_then(|n| n.text())
            .unwrap_or("")
            .trim()
            .to_string();

        let numbers: Vec<PhoneNumber> = contact
            .descendants()
            .filter(|n| n.has_tag_name("number"))
            .filter_map(|n| {
                let num = n.text()?.trim().to_string();
                if num.is_empty() {
                    return None;
                }
                let ntype = n.attribute("type").unwrap_or("home").to_string();
                Some(PhoneNumber {
                    number: num,
                    number_type: ntype,
                })
            })
            .collect();

        if !name.is_empty() || !numbers.is_empty() {
            contacts.push(PhonebookContact {
                phonebook_name: phonebook_name.to_string(),
                name: if name.is_empty() {
                    "Unbenannt".into()
                } else {
                    name
                },
                numbers,
            });
        }
    }

    Ok(contacts)
}

fn parse_tam_list_xml(xml: &str) -> Vec<TamInfo> {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };

    let mut list = Vec::new();
    for item in doc.descendants().filter(|n| n.has_tag_name("Item")) {
        let child = |tag: &str| -> String {
            item.children()
                .find(|c| c.has_tag_name(tag))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim()
                .to_string()
        };

        let display = child("Display") == "1";
        let enabled = child("Enable") == "1";
        if !display && !enabled {
            continue;
        }
        let Ok(index) = child("Index").parse::<u32>() else {
            continue;
        };
        let name = child("Name");
        list.push(TamInfo {
            index,
            name: if name.is_empty() {
                format!("Voicemail {}", index + 1)
            } else {
                name
            },
            enabled,
        });
    }

    list
}

fn parse_tam_messages_xml(xml: &str, default_tam: u32) -> Result<Vec<TamMessage>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid answering machine message XML: {e}")))?;

    let mut messages = Vec::new();
    for msg in doc.descendants().filter(|n| n.has_tag_name("Message")) {
        let child = |tag: &str| -> String {
            msg.children()
                .find(|c| c.has_tag_name(tag))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim()
                .to_string()
        };

        let Ok(message_index) = child("Index").parse::<u32>() else {
            continue;
        };
        let tam_index = child("Tam").parse::<u32>().unwrap_or(default_tam);

        messages.push(TamMessage {
            tam_index,
            message_index,
            caller: child("Number"),
            called: child("Called"),
            name: child("Name"),
            date: child("Date"),
            duration: child("Duration"),
            is_new: child("New") == "1",
            path: child("Path"),
        });
    }

    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_call_list_and_phonebook_and_tam() {
        let calls_xml = r#"<root>
          <Call>
            <Id>42</Id>
            <Type>2</Type>
            <Caller>01701234567</Caller>
            <Called>030123456</Called>
            <Name>Anna Beispiel</Name>
            <Device>FRITZ!Fon C6</Device>
            <Date>29.11.26 14:10</Date>
            <Duration>0:00</Duration>
          </Call>
        </root>"#;
        let calls = parse_call_list_xml(calls_xml).expect("parses calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].call_type, "missed");
        assert_eq!(calls[0].name, "Anna Beispiel");

        let pb_xml = r#"<phonebooks><phonebook name="Phonebook">
          <contact>
            <person><realName>Anna Beispiel</realName></person>
            <telephony><number type="mobile">01701234567</number></telephony>
          </contact>
        </phonebook></phonebooks>"#;
        let contacts = parse_phonebook_xml(pb_xml, "Phonebook").expect("parses phonebook");
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].numbers[0].number, "01701234567");

        let tam_xml = r#"<Root>
          <Message>
            <Index>0</Index>
            <Tam>0</Tam>
            <Number>01701234567</Number>
            <Called>030123456</Called>
            <Name>Anna Beispiel</Name>
            <Date>29.11.26 14:11</Date>
            <Duration>0:22</Duration>
            <New>1</New>
            <Path>/download.lua?path=/data/tam/rec/rec.0.000</Path>
          </Message>
        </Root>"#;
        let msgs = parse_tam_messages_xml(tam_xml, 0).expect("parses tam");
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].is_new);
        assert_eq!(msgs[0].duration, "0:22");
    }
}
