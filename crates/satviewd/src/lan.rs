//! Access from other devices at home: the web interface after entering a code,
//! and recordings and channels for TVs that support DLNA.
//!
//! The start script accepts these connections and marks each request with a
//! header, because the tuner guest itself is only reachable from its host.

use sat_core::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LanConfig {
    pub enabled: bool,
    /// TVs cannot enter a code, so this shows recordings to everybody at home.
    pub dlna: bool,
    /// What a new device has to enter.
    pub code: String,
    /// What a known device sends as a cookie.
    pub token: String,
    /// Identifies this server to TVs.
    pub id: String,
}

fn random(length: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0; length];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .map_err(|_| Error::Unsupported("Dieses System liefert keine Zufallszahlen".into()))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl LanConfig {
    /// A new code also signs out all devices.
    pub fn renew(&mut self) -> Result<()> {
        // 32 characters that are easy to tell apart
        const LETTERS: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz234567899";
        self.code = random(8)?
            .iter()
            .map(|byte| LETTERS[usize::from(byte % 32)] as char)
            .collect();
        self.token = hex(&random(24)?);
        if self.id.is_empty() {
            let id = hex(&random(16)?);
            self.id = format!(
                "{}-{}-{}-{}-{}",
                &id[..8],
                &id[8..12],
                &id[12..16],
                &id[16..20],
                &id[20..]
            );
        }
        Ok(())
    }

    pub fn knows(&self, cookie: Option<&str>) -> bool {
        let sent = cookie
            .into_iter()
            .flat_map(|cookie| cookie.split(';'))
            .find_map(|part| part.trim().strip_prefix("satviewer="));
        !self.token.is_empty() && sent.is_some_and(|sent| same(sent, &self.token))
    }

    pub fn accepts(&self, code: &str) -> bool {
        let code: String = code
            .chars()
            .filter(|letter| letter.is_ascii_alphanumeric())
            .collect();
        !self.code.is_empty() && same(&code.to_ascii_lowercase(), &self.code)
    }
}

/// Takes the same time wherever the first difference is.
fn same(one: &str, other: &str) -> bool {
    one.len() == other.len()
        && one
            .bytes()
            .zip(other.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// Stops guessing of the code.
#[derive(Debug, Default)]
pub struct Attempts {
    failed: u32,
    last: Option<Instant>,
}

impl Attempts {
    const ALLOWED: u32 = 10;
    const PAUSE: Duration = Duration::from_secs(600);

    pub fn blocked(&mut self) -> bool {
        if self.last.is_some_and(|last| last.elapsed() > Self::PAUSE) {
            *self = Self::default();
        }
        self.failed >= Self::ALLOWED
    }

    pub fn fail(&mut self) {
        self.failed += 1;
        self.last = Some(Instant::now());
    }
}

/// What a device at home may do. Settings, updates and starting programs stay
/// with the PC.
pub fn allowed(method: &str, path: &str) -> bool {
    match path {
        "/api/config" => method == "GET",
        "/api/status"
        | "/api/services"
        | "/api/services/update"
        | "/api/scan"
        | "/api/scan/stop"
        | "/api/search"
        | "/api/series"
        | "/api/series/delete"
        | "/api/epg"
        | "/api/epg/refresh"
        | "/api/guide"
        | "/api/timers"
        | "/api/timers/delete"
        | "/api/record"
        | "/api/record/stop"
        | "/api/recordings" => true,
        _ => ["/api/recordings/", "/mse/", "/stream/"]
            .iter()
            .any(|start| path.starts_with(start)),
    }
}

pub const LOGIN_HTML: &str = r#"<!doctype html>
<html lang="de">
<meta charset="utf-8" /><meta name="viewport" content="width=device-width, initial-scale=1" />
<title>SAT-Viewer</title><link rel="stylesheet" href="/style.css" />
<form class="login panel" method="post" action="/login">
<h1>SAT-Viewer</h1>
<label>Code <input name="code" autocomplete="off" autocapitalize="none" spellcheck="false" autofocus required /></label>
<p class="hint">Den Code zeigt SAT-Viewer am PC unter „Einstellungen“.</p>
<button class="button">Anmelden</button>
<p class="hint" data-kind="error" role="alert"><!--problem--></p>
</form>
</html>"#;

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            letter if letter < ' ' => out.push(' '),
            letter => out.push(letter),
        }
    }
    out
}

pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => {
                (byte as char).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

/// A folder or something to play.
pub struct Entry {
    pub id: String,
    pub title: String,
    /// `None` for folders.
    pub media: Option<Media>,
}

pub struct Media {
    pub address: String,
    pub mime: &'static str,
    /// Live channels have no size and no duration.
    pub size: Option<u64>,
    pub seconds: Option<f64>,
}

impl Entry {
    fn to_xml(&self, parent: &str) -> String {
        let (id, title) = (escape(&self.id), escape(&self.title));
        let Some(media) = &self.media else {
            return format!(
                r#"<container id="{id}" parentID="{parent}" restricted="1"><dc:title>{title}</dc:title><upnp:class>object.container.storageFolder</upnp:class></container>"#
            );
        };
        let mut details = String::new();
        if let Some(size) = media.size {
            details += &format!(r#" size="{size}""#);
        }
        if let Some(seconds) = media.seconds {
            let whole = seconds as u64;
            details += &format!(
                r#" duration="{}:{:02}:{:02}.000""#,
                whole / 3600,
                whole / 60 % 60,
                whole % 60
            );
        }
        // Jumping by byte needs a known size.
        let seek = if media.size.is_some() { "01" } else { "00" };
        format!(
            r#"<item id="{id}" parentID="{parent}" restricted="1"><dc:title>{title}</dc:title><upnp:class>object.item.videoItem</upnp:class><res protocolInfo="http-get:*:{}:DLNA.ORG_OP={seek}"{details}>{}</res></item>"#,
            media.mime,
            escape(&media.address)
        )
    }
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let length = xml[start..].find("</")?;
    Some(xml[start..start + length].trim())
}

fn answer(service: &str, action: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action}Response xmlns:u="urn:schemas-upnp-org:service:{service}:1">{body}</u:{action}Response></s:Body></s:Envelope>"#
    )
}

/// Answers a request of a TV. `list` returns the entries of a folder.
pub fn control(request: &str, list: &dyn Fn(&str) -> Option<Vec<Entry>>) -> Option<String> {
    let is = |action: &str| {
        request.contains(&format!(":{action} ")) || request.contains(&format!(":{action}>"))
    };
    if is("GetProtocolInfo") {
        let body = "<Source>http-get:*:video/mpeg:*,http-get:*:video/mp4:*</Source><Sink></Sink>";
        return Some(answer("ConnectionManager", "GetProtocolInfo", body));
    }
    for (action, body) in [
        ("GetSystemUpdateID", "<Id>1</Id>"),
        ("GetSearchCapabilities", "<SearchCaps></SearchCaps>"),
        ("GetSortCapabilities", "<SortCaps></SortCaps>"),
    ] {
        if is(action) {
            return Some(answer("ContentDirectory", action, body));
        }
    }
    if !is("Browse") {
        return None;
    }
    let id = tag(request, "ObjectID").unwrap_or("0");
    let (entries, total, parent) = if tag(request, "BrowseFlag") == Some("BrowseMetadata") {
        let root = Entry {
            id: id.to_string(),
            title: "SAT-Viewer".into(),
            media: None,
        };
        let parent = if id == "0" { "-1" } else { "0" };
        let entry = match id {
            "0" => root,
            _ => ["0", "aufnahmen", "sender"]
                .iter()
                .filter_map(|folder| list(folder))
                .flatten()
                .find(|entry| entry.id == id)?,
        };
        (vec![entry], 1, parent)
    } else {
        let entries = list(id)?;
        let number = |name| {
            tag(request, name)
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(0)
        };
        let count = match number("RequestedCount") {
            0 => usize::MAX,
            count => count,
        };
        let total = entries.len();
        let part = entries
            .into_iter()
            .skip(number("StartingIndex"))
            .take(count)
            .collect();
        (part, total, id)
    };
    let items: String = entries.iter().map(|entry| entry.to_xml(parent)).collect();
    let didl = format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/">{items}</DIDL-Lite>"#
    );
    Some(answer(
        "ContentDirectory",
        "Browse",
        &format!(
            "<Result>{}</Result><NumberReturned>{}</NumberReturned><TotalMatches>{total}</TotalMatches><UpdateID>1</UpdateID>",
            escape(&didl),
            entries.len()
        ),
    ))
}

pub fn device_xml(id: &str) -> String {
    let service = |name: &str| {
        format!(
            "<service><serviceType>urn:schemas-upnp-org:service:{name}:1</serviceType><serviceId>urn:upnp-org:serviceId:{name}</serviceId><SCPDURL>/dlna/{name}.xml</SCPDURL><controlURL>/dlna/control</controlURL><eventSubURL>/dlna/events</eventSubURL></service>"
        )
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><root xmlns="urn:schemas-upnp-org:device-1-0"><specVersion><major>1</major><minor>0</minor></specVersion><device><deviceType>urn:schemas-upnp-org:device:MediaServer:1</deviceType><friendlyName>SAT-Viewer</friendlyName><manufacturer>SAT-Viewer</manufacturer><modelName>SAT-Viewer</modelName><UDN>uuid:{}</UDN><dlna:X_DLNADOC xmlns:dlna="urn:schemas-dlna-org:device-1-0">DMS-1.50</dlna:X_DLNADOC><serviceList>{}{}</serviceList></device></root>"#,
        escape(id),
        service("ContentDirectory"),
        service("ConnectionManager")
    )
}

/// Describes the actions of a service, which some TVs read first.
pub fn service_xml(name: &str) -> Option<String> {
    type Action = (&'static str, &'static [(&'static str, bool)]);
    let actions: &[Action] = match name {
        "ContentDirectory" => &[
            (
                "Browse",
                &[
                    ("ObjectID", true),
                    ("BrowseFlag", true),
                    ("Filter", true),
                    ("StartingIndex", true),
                    ("RequestedCount", true),
                    ("SortCriteria", true),
                    ("Result", false),
                    ("NumberReturned", false),
                    ("TotalMatches", false),
                    ("UpdateID", false),
                ],
            ),
            ("GetSystemUpdateID", &[("Id", false)]),
            ("GetSearchCapabilities", &[("SearchCaps", false)]),
            ("GetSortCapabilities", &[("SortCaps", false)]),
        ],
        "ConnectionManager" => &[("GetProtocolInfo", &[("Source", false), ("Sink", false)])],
        _ => return None,
    };
    let list: String = actions
        .iter()
        .map(|(action, arguments)| {
            let arguments: String = arguments
                .iter()
                .map(|(argument, is_input)| {
                    let direction = if *is_input { "in" } else { "out" };
                    format!("<argument><name>{argument}</name><direction>{direction}</direction><relatedStateVariable>A_ARG_TYPE_{argument}</relatedStateVariable></argument>")
                })
                .collect();
            format!("<action><name>{action}</name><argumentList>{arguments}</argumentList></action>")
        })
        .collect();
    let mut names: Vec<&str> = actions
        .iter()
        .flat_map(|(_, arguments)| arguments.iter().map(|(argument, _)| *argument))
        .collect();
    names.sort_unstable();
    names.dedup();
    let variables: String = names
        .iter()
        .map(|name| {
            let is_number = ["StartingIndex", "RequestedCount", "NumberReturned", "TotalMatches", "UpdateID", "Id"]
                .contains(name);
            let kind = if is_number { "ui4" } else { "string" };
            format!(r#"<stateVariable sendEvents="no"><name>A_ARG_TYPE_{name}</name><dataType>{kind}</dataType></stateVariable>"#)
        })
        .collect();
    Some(format!(
        r#"<?xml version="1.0" encoding="utf-8"?><scpd xmlns="urn:schemas-upnp-org:service-1-0"><specVersion><major>1</major><minor>0</minor></specVersion><actionList>{list}</actionList><serviceStateTable>{variables}</serviceStateTable></scpd>"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_need_the_code_once() {
        let mut lan = LanConfig::default();
        assert!(!lan.accepts("") && !lan.knows(Some("satviewer=")));
        lan.renew().unwrap();
        assert_eq!((lan.code.len(), lan.id.len()), (8, 36));
        let spoken = format!("{}-{}", lan.code[..4].to_uppercase(), &lan.code[4..]);
        assert!(lan.accepts(&spoken) && !lan.accepts(&lan.code[..7]));
        let cookie = format!("a=b; satviewer={}", lan.token);
        assert!(lan.knows(Some(&cookie)) && !lan.knows(Some("satviewer=x")) && !lan.knows(None));
        let id = lan.id.clone();
        lan.renew().unwrap();
        assert!(!lan.knows(Some(&cookie)));
        assert_eq!(lan.id, id);

        let mut attempts = Attempts::default();
        for _ in 0..10 {
            assert!(!attempts.blocked());
            attempts.fail();
        }
        assert!(attempts.blocked());
    }

    #[test]
    fn devices_cannot_change_the_pc() {
        for path in [
            "/api/play",
            "/api/update",
            "/api/shutdown",
            "/api/doctor",
            "/api/lan",
        ] {
            assert!(!allowed("POST", path), "{path}");
        }
        assert!(!allowed("PUT", "/api/config") && allowed("GET", "/api/config"));
        assert!(allowed("GET", "/mse/5") && allowed("POST", "/api/recordings/delete"));
    }

    #[test]
    fn tv_browses_folders_in_parts() {
        let list = |id: &str| {
            (id == "aufnahmen").then(|| {
                (0..5)
                    .map(|number| Entry {
                        id: format!("film{number}"),
                        title: "Tom & Jerry".into(),
                        media: Some(Media {
                            address: "http://pc/a.ts".into(),
                            mime: "video/mpeg",
                            size: Some(7),
                            seconds: Some(3_725.4),
                        }),
                    })
                    .collect()
            })
        };
        let request = "<u:Browse xmlns:u=\"x\"><ObjectID>aufnahmen</ObjectID><BrowseFlag>BrowseDirectChildren</BrowseFlag><StartingIndex>3</StartingIndex><RequestedCount>10</RequestedCount></u:Browse>";
        let answer = control(request, &list).unwrap();
        assert!(answer.contains("<NumberReturned>2</NumberReturned><TotalMatches>5<"));
        assert!(answer.contains("duration=&quot;1:02:05.000&quot;"));
        assert!(answer.contains("Tom &amp;amp; Jerry") && !answer.contains("film2"));
        assert!(control("<u:Browse ><ObjectID>x</ObjectID>", &list).is_none());
        let single = "<u:Browse ><ObjectID>film1</ObjectID><BrowseFlag>BrowseMetadata</BrowseFlag>";
        assert!(control(single, &list).unwrap().contains("film1"));
        assert!(control("<u:GetProtocolInfo>", &list).is_some());
        assert!(service_xml("ContentDirectory").unwrap().contains("Browse"));
    }
}
