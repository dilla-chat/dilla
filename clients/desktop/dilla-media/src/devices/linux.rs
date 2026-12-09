//! What the sound server lists, filtered the way KDE's applet filters it (pure, so it runs under test on any
//! platform), and the ALSA fallback's filter for a machine with no PipeWire or PulseAudio.

use std::collections::HashSet;

use super::Device;

/// One source or sink as the sound server reports it, reduced to what the filters read.
pub(crate) struct ServerNode {
    /// What [`Device::id`] holds: cpal's `pulseaudio:<name>`.
    pub id: String,
    pub description: Option<String>,
    pub name: String,
    /// A source that records a sink's output (`monitor_of_sink_index` is set).
    pub monitor: bool,
    /// The active port's availability: `Some(false)` only for "not available" (an unplugged jack), `None` for no ports
    /// or an unknown state.
    pub port_available: Option<bool>,
    /// `node.virtual = "true"`, such as a vendor application's virtual microphone.
    pub virtual_node: bool,
}

/// The nodes the desktop applet shows: no monitors, no unplugged ports, no virtual nodes. Server order is kept; equal
/// labels get " (2)", " (3)" so the picker's entries stay distinguishable.
pub(crate) fn visible(nodes: &[ServerNode]) -> Vec<Device> {
    let shown: Vec<(&ServerNode, &str)> = nodes
        .iter()
        .filter(|n| !n.monitor && n.port_available != Some(false) && !n.virtual_node)
        .map(|n| (n, n.description.as_deref().unwrap_or(&n.name)))
        .collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(shown.len());
    for (node, label) in shown {
        let mut name = label.to_owned();
        let mut n = 2;
        while !used.insert(name.clone()) {
            name = format!("{label} ({n})");
            n += 1;
        }
        out.push(Device {
            id: node.id.clone(),
            name,
        });
    }
    out
}

/// The ALSA fallback keeps `default` and one `sysdefault:CARD=<x>` per card: the plugin PCMs (`null`, `pulse`, `upmix` …)
/// and the per-card variants (`hw`, `plughw`, `front`, `iec958`, `dsnoop` …) are not devices a person chooses.
pub(crate) fn keep_alsa_pcm(pcm: &str) -> bool {
    pcm == "default"
        || pcm
            .strip_prefix("sysdefault:CARD=")
            .is_some_and(|card| !card.is_empty() && !card.contains(','))
}

/// An ALSA card's label: its name before the first ", " (`"Name, USB Audio"` is `"Name"`).
pub(crate) fn alsa_label(desc_first_line: &str) -> String {
    desc_first_line
        .split_once(", ")
        .map_or(desc_first_line, |(card, _)| card)
        .to_owned()
}

/// A connection to the sound server (PipeWire through pipewire-pulse, or PulseAudio) for listing: the monitor, port and
/// virtual flags the filters read are not on cpal's public types.
#[cfg(target_os = "linux")]
pub(crate) struct Server {
    client: pulseaudio::Client,
}

#[cfg(target_os = "linux")]
impl Server {
    /// Connects. `Client::from_env` has no socket timeout, so it runs on a thread that is abandoned if the server never
    /// answers, as cpal's own pulse host does it.
    pub(crate) fn connect() -> Result<Self, cpal::Error> {
        const INIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let name = std::ffi::CString::new(format!("dilla-devices-{}", std::process::id()))
                .expect("no NUL in a process id");
            let _ = tx.send(pulseaudio::Client::from_env(&name));
        });
        match rx.recv_timeout(INIT_TIMEOUT) {
            Ok(Ok(client)) => Ok(Self { client }),
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(cpal::Error::with_message(
                cpal::ErrorKind::HostUnavailable,
                "the sound server did not answer",
            )),
        }
    }

    /// The inputs (`input`) or the outputs, in the server's order, before filtering.
    pub(crate) fn nodes(&self, input: bool) -> Result<Vec<ServerNode>, cpal::Error> {
        use futures::executor::block_on;
        if input {
            let sources = block_on(self.client.list_sources())?;
            Ok(sources
                .iter()
                .map(|s| {
                    node(
                        &s.name,
                        s.description.as_deref(),
                        s.monitor_of_sink_index.is_some(),
                        active_port(&s.ports, s.active_port),
                        &s.props,
                    )
                })
                .collect())
        } else {
            let sinks = block_on(self.client.list_sinks())?;
            Ok(sinks
                .iter()
                .map(|s| {
                    node(
                        &s.name,
                        s.description.as_deref(),
                        false,
                        active_port(&s.ports, s.active_port),
                        &s.props,
                    )
                })
                .collect())
        }
    }
}

#[cfg(target_os = "linux")]
fn active_port(ports: &[pulseaudio::protocol::port_info::PortInfo], active: usize) -> Option<bool> {
    use pulseaudio::protocol::port_info::PortAvailable;
    match ports.get(active)?.available {
        PortAvailable::No => Some(false),
        PortAvailable::Yes => Some(true),
        PortAvailable::Unknown => None,
    }
}

#[cfg(target_os = "linux")]
fn node(
    name: &std::ffi::CStr,
    description: Option<&std::ffi::CStr>,
    monitor: bool,
    port_available: Option<bool>,
    props: &pulseaudio::protocol::Props,
) -> ServerNode {
    let name = name.to_string_lossy().into_owned();
    let virtual_node = props
        .get_bytes(c"node.virtual")
        .is_some_and(|v| v.strip_suffix(&[0]).unwrap_or(v) == b"true");
    ServerNode {
        id: cpal::DeviceId::new(cpal::HostId::PulseAudio, &name).to_string(),
        description: description.map(|d| d.to_string_lossy().into_owned()),
        name,
        monitor,
        port_available,
        virtual_node,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, description: Option<&str>) -> ServerNode {
        ServerNode {
            id: format!("pulseaudio:{name}"),
            description: description.map(str::to_owned),
            name: name.to_owned(),
            monitor: false,
            port_available: None,
            virtual_node: false,
        }
    }

    #[test]
    fn server_list_matches_the_desktop_applet() {
        let nodes = vec![
            node("usb-headset", Some("USB Headset Pro")),
            ServerNode {
                monitor: true,
                ..node("usb-headset.monitor", Some("Monitor of USB Headset Pro"))
            },
            node("webcam", Some("Webcam Digital Stereo (IEC958)")),
            ServerNode {
                port_available: Some(false),
                ..node("usb-mic", Some("USB Audio Microphone"))
            },
            ServerNode {
                virtual_node: true,
                ..node("vendor-virtual", Some("Vendor Virtual Microphone"))
            },
        ];
        let shown = visible(&nodes);
        let labels: Vec<&str> = shown.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            labels,
            ["USB Headset Pro", "Webcam Digital Stereo (IEC958)"]
        );
        assert_eq!(shown[0].id, "pulseaudio:usb-headset");
        assert_eq!(shown[1].id, "pulseaudio:webcam");
    }

    #[test]
    fn unavailable_ports_hide_and_return() {
        let with = |port_available| {
            visible(&[ServerNode {
                port_available,
                ..node("usb-mic", Some("USB Audio Microphone"))
            }])
        };
        assert!(with(Some(false)).is_empty());
        assert_eq!(with(Some(true)).len(), 1);
        assert_eq!(with(None).len(), 1);
    }

    #[test]
    fn a_node_without_a_description_shows_its_name() {
        let shown = visible(&[node("plain-node", None)]);
        assert_eq!(shown[0].name, "plain-node");
    }

    #[test]
    fn equal_descriptions_stay_distinguishable() {
        let shown = visible(&[
            node("first", Some("USB Audio")),
            node("second", Some("USB Audio")),
        ]);
        let labels: Vec<&str> = shown.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(labels, ["USB Audio", "USB Audio (2)"]);
        assert_eq!(shown[1].id, "pulseaudio:second");
    }

    #[test]
    fn alsa_fallback_keeps_one_entry_per_card() {
        let mut hints: Vec<String> = [
            "null",
            "lavrate",
            "samplerate",
            "speexrate",
            "jack",
            "oss",
            "pipewire",
            "pulse",
            "speex",
            "upmix",
            "vdownmix",
            "default",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        for card in ["CardA", "CardB"] {
            hints.push(format!("sysdefault:CARD={card}"));
            for kind in [
                "front",
                "hw",
                "plughw",
                "dsnoop",
                "iec958",
                "hdmi",
                "dmix",
                "surround40",
            ] {
                hints.push(format!("{kind}:CARD={card},DEV=0"));
            }
        }
        assert_eq!(hints.len(), 30);
        let kept: Vec<&str> = hints
            .iter()
            .map(String::as_str)
            .filter(|h| keep_alsa_pcm(h))
            .collect();
        assert_eq!(
            kept,
            ["default", "sysdefault:CARD=CardA", "sysdefault:CARD=CardB"]
        );
    }

    #[test]
    fn alsa_label_is_the_card_name() {
        assert_eq!(alsa_label("CardA Name, USB Audio"), "CardA Name");
        assert_eq!(alsa_label("Single"), "Single");
    }
}
