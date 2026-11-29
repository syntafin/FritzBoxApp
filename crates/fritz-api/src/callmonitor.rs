use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CallMonitorEventKind {
    Ring,
    Call,
    Connect,
    Disconnect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallMonitorEvent {
    pub timestamp: String,
    pub kind: CallMonitorEventKind,
    pub connection_id: String,
    pub caller: Option<String>,
    pub called: Option<String>,
    pub extension: Option<String>,
    pub duration_seconds: Option<u64>,
}

/// Parses a single semicolon-separated line from the FRITZ!Box CallMonitor (TCP port 1012).
///
/// Formats:
/// - `DD.MM.YY HH:MM:SS;RING;connection_id;caller;called;line;`
/// - `DD.MM.YY HH:MM:SS;CALL;connection_id;extension;caller;called;line;`
/// - `DD.MM.YY HH:MM:SS;CONNECT;connection_id;extension;number;`
/// - `DD.MM.YY HH:MM:SS;DISCONNECT;connection_id;duration_secs;`
pub fn parse_callmonitor_line(line: &str) -> Option<CallMonitorEvent> {
    let parts: Vec<&str> = line.trim().split(';').collect();
    if parts.len() < 4 {
        return None;
    }

    let timestamp = parts[0].to_string();
    let kind_str = parts[1];
    let connection_id = parts[2].to_string();

    let non_empty = |idx: usize| -> Option<String> {
        parts
            .get(idx)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    match kind_str {
        "RING" => Some(CallMonitorEvent {
            timestamp,
            kind: CallMonitorEventKind::Ring,
            connection_id,
            caller: non_empty(3),
            called: non_empty(4),
            extension: None,
            duration_seconds: None,
        }),
        "CALL" => Some(CallMonitorEvent {
            timestamp,
            kind: CallMonitorEventKind::Call,
            connection_id,
            extension: non_empty(3),
            caller: non_empty(4),
            called: non_empty(5),
            duration_seconds: None,
        }),
        "CONNECT" => Some(CallMonitorEvent {
            timestamp,
            kind: CallMonitorEventKind::Connect,
            connection_id,
            extension: non_empty(3),
            caller: non_empty(4),
            called: None,
            duration_seconds: None,
        }),
        "DISCONNECT" => Some(CallMonitorEvent {
            timestamp,
            kind: CallMonitorEventKind::Disconnect,
            connection_id,
            caller: None,
            called: None,
            extension: None,
            duration_seconds: parts.get(3).and_then(|s| s.trim().parse::<u64>().ok()),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_callmonitor_event_types() {
        let ring = parse_callmonitor_line("29.11.26 15:05:10;RING;0;01701234567;030987654;SIP0;")
            .expect("ring parses");
        assert_eq!(ring.kind, CallMonitorEventKind::Ring);
        assert_eq!(ring.caller.as_deref(), Some("01701234567"));
        assert_eq!(ring.called.as_deref(), Some("030987654"));

        let call = parse_callmonitor_line("29.11.26 15:06:00;CALL;1;10;030987654;01701234567;SIP0;")
            .expect("call parses");
        assert_eq!(call.kind, CallMonitorEventKind::Call);
        assert_eq!(call.called.as_deref(), Some("01701234567"));

        let connect =
            parse_callmonitor_line("29.11.26 15:06:05;CONNECT;1;10;01701234567;").expect("connect");
        assert_eq!(connect.kind, CallMonitorEventKind::Connect);

        let disc =
            parse_callmonitor_line("29.11.26 15:07:05;DISCONNECT;1;60;").expect("disconnect");
        assert_eq!(disc.kind, CallMonitorEventKind::Disconnect);
        assert_eq!(disc.duration_seconds, Some(60));
    }
}
